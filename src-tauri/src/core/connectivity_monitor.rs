use crate::config::{Config, IVerge};
use crate::core::CoreManager;
use crate::core::handle::Handle;
use crate::core::notify::handle::Handle as NotifyHandle;
use crate::process::AsyncHandler;
use clash_verge_logging::{Type, logging};
use clash_verge_proxy_view::{ProxyGroupView, ProxyMemberRef, ProxyViewV1};
use clash_verge_task::scheduled_task::{self, Mailbox, Next, ScheduledTask};
use futures::future::join_all;
use parking_lot::Mutex;
use std::collections::HashSet;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex as AsyncMutex;
use tokio::time::Instant;

const DEFAULT_URL: &str = "https://www.google.com/generate_204";
const DEFAULT_INTERVAL_SECONDS: u64 = 60;
const MIN_INTERVAL_SECONDS: u64 = 10;
const MAX_INTERVAL_SECONDS: u64 = 86_400;
const DEFAULT_LATENCY_THRESHOLD_MS: u32 = 800;
const MIN_LATENCY_THRESHOLD_MS: u32 = 50;
const MAX_LATENCY_THRESHOLD_MS: u32 = 60_000;
const DEFAULT_TIMEOUT_MS: u32 = 5000;
const MIN_TIMEOUT_MS: u32 = 500;
const MAX_TIMEOUT_MS: u32 = 30_000;
const ROUND_BUDGET: Duration = Duration::from_secs(60);
const MAX_CONCURRENT_PROBES: usize = 4;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConnectivityStatus {
    pub enabled: bool,
    pub running: bool,
    pub url: String,
    pub interval_seconds: u64,
    pub latency_threshold_ms: u32,
    pub timeout_ms: u32,
    pub group_name: Option<String>,
    pub current_node: Option<String>,
    pub selected_node: Option<String>,
    pub last_delay_ms: Option<u32>,
    pub last_checked_at: Option<i64>,
    pub last_action: String,
    pub message: String,
    pub backup_nodes: Vec<String>,
    pub use_main_list: bool,
    pub rotation_cursor: usize,
}

impl Default for ConnectivityStatus {
    fn default() -> Self {
        Self {
            enabled: false,
            running: false,
            url: DEFAULT_URL.into(),
            interval_seconds: DEFAULT_INTERVAL_SECONDS,
            latency_threshold_ms: DEFAULT_LATENCY_THRESHOLD_MS,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            group_name: None,
            current_node: None,
            selected_node: None,
            last_delay_ms: None,
            last_checked_at: None,
            last_action: "disabled".into(),
            message: "Scheduled connectivity check is disabled".into(),
            backup_nodes: Vec::new(),
            use_main_list: false,
            rotation_cursor: 0,
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConnectivityProbe {
    pub node: String,
    pub delay_ms: u32,
    pub ok: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConnectivityCheckResult {
    pub status: ConnectivityStatus,
    pub probed: Vec<ConnectivityProbe>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConnectivityCandidates {
    pub groups: Vec<String>,
    pub group_name: Option<String>,
    pub main_list_nodes: Vec<String>,
    pub backup_nodes: Vec<String>,
}

#[derive(Clone, Debug)]
struct EffectiveSettings {
    enabled: bool,
    url: String,
    interval_seconds: u64,
    latency_threshold_ms: u32,
    timeout_ms: u32,
    backup_nodes: Vec<String>,
    use_main_list: bool,
    main_group: Option<String>,
}

impl EffectiveSettings {
    fn from_verge(verge: &IVerge) -> Self {
        let url = verge
            .connectivity_check_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .map_or_else(|| DEFAULT_URL.to_owned(), str::to_owned);
        let main_group = verge
            .connectivity_main_group
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned);
        let backup_nodes = verge
            .connectivity_backup_nodes
            .clone()
            .unwrap_or_default()
            .into_iter()
            .map(|node| node.as_str().to_owned())
            .filter(|node| !node.trim().is_empty())
            .collect();

        Self {
            enabled: verge.enable_scheduled_connectivity_check.unwrap_or(false),
            url,
            interval_seconds: verge
                .connectivity_check_interval_seconds
                .unwrap_or(DEFAULT_INTERVAL_SECONDS)
                .clamp(MIN_INTERVAL_SECONDS, MAX_INTERVAL_SECONDS),
            latency_threshold_ms: verge
                .connectivity_check_latency_threshold_ms
                .unwrap_or(DEFAULT_LATENCY_THRESHOLD_MS)
                .clamp(MIN_LATENCY_THRESHOLD_MS, MAX_LATENCY_THRESHOLD_MS),
            timeout_ms: verge
                .connectivity_check_timeout_ms
                .unwrap_or(DEFAULT_TIMEOUT_MS)
                .clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
            backup_nodes,
            use_main_list: verge.connectivity_use_main_list.unwrap_or(false),
            main_group,
        }
    }
}

static STATUS: LazyLock<Mutex<ConnectivityStatus>> = LazyLock::new(|| Mutex::new(ConnectivityStatus::default()));
static RUN_GUARD: LazyLock<AsyncMutex<()>> = LazyLock::new(|| AsyncMutex::new(()));
static MONITOR_REQUESTS: LazyLock<Arc<Mailbox<IVerge>>> = LazyLock::new(|| {
    AsyncHandler::start_driver(scheduled_task::new(ConnectivitySchedule::default(), execute_scheduled))
});

fn connectivity_patch(verge: &IVerge) -> IVerge {
    IVerge {
        enable_scheduled_connectivity_check: verge.enable_scheduled_connectivity_check,
        connectivity_check_url: verge.connectivity_check_url.clone(),
        connectivity_check_interval_seconds: verge.connectivity_check_interval_seconds,
        connectivity_check_latency_threshold_ms: verge.connectivity_check_latency_threshold_ms,
        connectivity_check_timeout_ms: verge.connectivity_check_timeout_ms,
        connectivity_backup_nodes: verge.connectivity_backup_nodes.clone(),
        connectivity_use_main_list: verge.connectivity_use_main_list,
        connectivity_main_group: verge.connectivity_main_group.clone(),
        ..IVerge::default()
    }
}

pub(crate) async fn init() {
    let _write = Config::lock_config_write().await;
    let verge = Config::verge().await.data_arc();
    let settings = EffectiveSettings::from_verge(&verge);
    {
        let mut status = STATUS.lock();
        sync_settings_status(&mut status, &settings);
    }
    publish_settings(&verge);
}

pub(crate) fn publish_settings(verge: &IVerge) {
    let patch = connectivity_patch(verge);
    MONITOR_REQUESTS.update(|pending| {
        pending.patch_config(&patch);
        true
    });
}

pub(crate) async fn current_status() -> ConnectivityStatus {
    let settings = EffectiveSettings::from_verge(&Config::verge().await.latest_arc());
    let mut status = STATUS.lock().clone();
    sync_settings_status(&mut status, &settings);
    status
}

fn sync_settings_status(status: &mut ConnectivityStatus, settings: &EffectiveSettings) {
    let was_enabled = status.enabled;
    apply_settings(status, settings);
    if settings.enabled != was_enabled {
        status.last_action = if settings.enabled { "ok" } else { "disabled" }.into();
        status.message = if settings.enabled {
            "Scheduled connectivity check enabled; waiting for first check".into()
        } else {
            "Scheduled connectivity check is disabled".into()
        };
    }
}

fn emit_status(status: &ConnectivityStatus) {
    if crate::APP_HANDLE.get().is_some() {
        NotifyHandle::notify_connectivity_check_updated(status);
    }
}

pub(crate) async fn candidates() -> anyhow::Result<ConnectivityCandidates> {
    let settings = EffectiveSettings::from_verge(&Config::verge().await.latest_arc());
    let view = load_view().await?;
    let group_name = select_group_name_from_view(&view, settings.main_group.as_deref());
    let main_list_nodes = group_name
        .as_deref()
        .and_then(|name| view.groups.iter().find(|group| group.name.as_str() == name))
        .map_or_default(main_list_nodes);

    Ok(ConnectivityCandidates {
        groups: view.groups.iter().map(|group| group.name.as_str().to_owned()).collect(),
        group_name,
        main_list_nodes,
        backup_nodes: settings.backup_nodes,
    })
}

#[derive(Default)]
struct ConnectivitySchedule {
    settings: IVerge,
    due: Option<Instant>,
}

impl ScheduledTask for ConnectivitySchedule {
    type Input = IVerge;
    type Work = ();
    type Output = ();

    fn on_input(&mut self, input: IVerge, now: Instant) {
        let previous_enabled = self.settings.enable_scheduled_connectivity_check.unwrap_or(false);
        let previous_interval = effective_interval(&self.settings);
        self.settings.patch_config(&input);
        let enabled = self.settings.enable_scheduled_connectivity_check.unwrap_or(false);
        let interval = effective_interval(&self.settings);
        if !enabled {
            self.due = None;
        } else if self.due.is_none() || !previous_enabled || previous_interval != interval {
            self.due = Some(now + Duration::from_secs(interval));
        }
    }

    fn next(&mut self, now: Instant) -> Next<()> {
        if self.due.is_some_and(|due| due <= now) {
            self.due = None;
            return Next::Run(());
        }
        self.due.map_or(Next::Idle, Next::At)
    }

    fn finished(&mut self, _: (), _: std::thread::Result<()>, now: Instant) {
        if self.settings.enable_scheduled_connectivity_check.unwrap_or(false) {
            self.due = Some(now + Duration::from_secs(effective_interval(&self.settings)));
        }
    }
}

fn effective_interval(verge: &IVerge) -> u64 {
    verge
        .connectivity_check_interval_seconds
        .unwrap_or(DEFAULT_INTERVAL_SECONDS)
        .clamp(MIN_INTERVAL_SECONDS, MAX_INTERVAL_SECONDS)
}

async fn execute_scheduled(_: ()) {
    let result = run_once().await;
    if result.status.last_action == "error" {
        logging!(
            warn,
            Type::Core,
            "Scheduled connectivity check error: {}",
            result.status.message
        );
    }
}

pub(crate) async fn run_once() -> ConnectivityCheckResult {
    let _guard = RUN_GUARD.lock().await;
    let settings = EffectiveSettings::from_verge(&Config::verge().await.latest_arc());
    let mut status = {
        let mut current = STATUS.lock();
        apply_settings(&mut current, &settings);
        current.running = true;
        current.clone()
    };
    emit_status(&status);
    let probed = execute_check(&settings, &mut status).await;
    status.running = false;
    status.last_checked_at = now_epoch_seconds();
    *STATUS.lock() = status.clone();
    emit_status(&status);
    ConnectivityCheckResult { status, probed }
}

async fn execute_check(settings: &EffectiveSettings, status: &mut ConnectivityStatus) -> Vec<ConnectivityProbe> {
    let deadline = Instant::now() + ROUND_BUDGET;
    let mut probed = Vec::new();
    let view = match load_view().await {
        Ok(view) => view,
        Err(err) => {
            set_error(status, format_args!("failed to load proxy view: {err:#}"));
            return probed;
        }
    };
    let Some(group) = select_group(&view, settings.main_group.as_deref()) else {
        set_error(status, "no selector proxy group available");
        return probed;
    };
    status.group_name = Some(group.name.as_str().to_owned());
    let main_nodes = main_list_nodes(group);
    let current_node = group.now.as_deref().filter(|name| !name.is_empty()).map(str::to_owned);
    status.current_node = current_node.clone();

    if let Some((delay, node)) = check_current(settings, current_node.as_deref(), deadline, &mut probed).await {
        finish_ok(status, &node, delay, "ok");
        return probed;
    }

    let backup_order: Vec<&str> = ordered_rotation(&settings.backup_nodes, status.rotation_cursor)
        .into_iter()
        .map(String::as_str)
        .collect();
    let known_failed = failed_node_names(&probed);
    let backup_probes = probe_batch(settings, &backup_order, &known_failed, deadline).await;
    probed.extend(backup_probes.iter().cloned());
    let candidates = ranked_candidates(&backup_probes);
    let fallback_steps = candidates.first().map_or(1, |(_, _, step)| step + 1);
    if let Some((winner, delay, step)) = switch_first_available(group, &candidates, "switched", status).await {
        status.rotation_cursor = next_cursor(settings.backup_nodes.len(), status.rotation_cursor, step + 1);
        status.message = format!("switched to backup node {winner} ({delay} ms)");
        return probed;
    }
    status.rotation_cursor = next_cursor(settings.backup_nodes.len(), status.rotation_cursor, fallback_steps);

    if settings.use_main_list {
        let known_failed = failed_node_names(&probed);
        let main_order: Vec<&str> = main_nodes
            .iter()
            .map(String::as_str)
            .filter(|node| current_node.as_deref() != Some(*node) && !known_failed.contains(*node))
            .collect();
        let main_probes = probe_batch(settings, &main_order, &known_failed, deadline).await;
        probed.extend(main_probes.iter().cloned());
        let candidates = ranked_candidates(&main_probes);
        if let Some((winner, delay, _)) = switch_first_available(group, &candidates, "main_list_switched", status).await
        {
            status.message = format!("switched to main list node {winner} ({delay} ms)");
            return probed;
        }
    }

    disable_clash(status).await;
    probed
}

async fn check_current(
    settings: &EffectiveSettings,
    current_node: Option<&str>,
    deadline: Instant,
    probed: &mut Vec<ConnectivityProbe>,
) -> Option<(u32, String)> {
    let node = current_node?;
    let probe = probe_one(settings, node, &HashSet::new(), deadline).await;
    let result = probe.ok.then(|| (probe.delay_ms, probe.node.clone()));
    probed.push(probe);
    result
}

async fn probe_batch(
    settings: &EffectiveSettings,
    nodes: &[&str],
    known_failed: &HashSet<&str>,
    deadline: Instant,
) -> Vec<ConnectivityProbe> {
    let mut probes = Vec::with_capacity(nodes.len());
    for chunk in nodes.chunks(MAX_CONCURRENT_PROBES) {
        let batch = chunk
            .iter()
            .map(|node| Box::pin(probe_one(settings, node, known_failed, deadline)));
        probes.extend(join_all(batch).await);
    }
    probes
}

async fn probe_one(
    settings: &EffectiveSettings,
    node: &str,
    known_failed: &HashSet<&str>,
    deadline: Instant,
) -> ConnectivityProbe {
    let timeout = probe_timeout(settings, deadline);
    let delay = if known_failed.contains(node) || timeout == 0 {
        0
    } else {
        probe_delay(settings, node, timeout).await
    };
    ConnectivityProbe {
        node: node.to_owned(),
        delay_ms: delay,
        ok: is_ok(delay, settings.latency_threshold_ms),
    }
}

fn probe_timeout(settings: &EffectiveSettings, deadline: Instant) -> u32 {
    let remaining = deadline.saturating_duration_since(Instant::now()).as_millis();
    match u32::try_from(remaining) {
        Ok(remaining) if remaining > 0 => settings.timeout_ms.min(remaining),
        _ => 0,
    }
}

fn failed_node_names(probed: &[ConnectivityProbe]) -> HashSet<&str> {
    probed
        .iter()
        .filter(|probe| !probe.ok)
        .map(|probe| probe.node.as_str())
        .collect()
}

fn ranked_candidates(probes: &[ConnectivityProbe]) -> Vec<(String, u32, usize)> {
    let mut indices: Vec<usize> = probes
        .iter()
        .enumerate()
        .filter(|(_, probe)| probe.ok && probe.delay_ms > 0)
        .map(|(index, _)| index)
        .collect();
    indices.sort_by(|&left, &right| {
        probes[left]
            .delay_ms
            .cmp(&probes[right].delay_ms)
            .then_with(|| left.cmp(&right))
    });
    indices
        .into_iter()
        .map(|index| (probes[index].node.clone(), probes[index].delay_ms, index))
        .collect()
}

async fn switch_first_available(
    group: &ProxyGroupView,
    candidates: &[(String, u32, usize)],
    action: &str,
    status: &mut ConnectivityStatus,
) -> Option<(String, u32, usize)> {
    for (node, delay, step) in candidates {
        match switch_node(group, node).await {
            Ok(()) => {
                finish_ok(status, node, *delay, action);
                return Some((node.clone(), *delay, *step));
            }
            Err(err) => logging!(warn, Type::Core, "failed to switch to {node}: {err:#}"),
        }
    }
    None
}

async fn disable_clash(status: &mut ConnectivityStatus) {
    let patch = IVerge {
        enable_system_proxy: Some(false),
        enable_tun_mode: Some(false),
        ..IVerge::default()
    };
    let patch_error = match crate::feat::patch_verge(&patch, false).await {
        Ok(()) => None,
        Err(err) => {
            logging!(
                warn,
                Type::Core,
                "failed to disable system proxy and TUN before stopping Clash: {err:#}"
            );
            Some(format!("{err:#}"))
        }
    };
    let stop_result = CoreManager::global().stop_core().await;
    status.last_delay_ms = None;
    status.selected_node = None;
    match stop_result {
        Ok(()) => {
            status.last_action = "clash_disabled".into();
            status.message = match patch_error {
                None => "no reachable node; system proxy and TUN disabled and Clash stopped".into(),
                Some(err) => format!("no reachable node; Clash stopped (system proxy/TUN patch failed: {err})"),
            };
        }
        Err(err) => set_error(
            status,
            format_args!("failed to stop Clash: {err:#}; system proxy/TUN patch: {patch_error:?}"),
        ),
    }
}

async fn switch_node(group: &ProxyGroupView, node: &str) -> anyhow::Result<()> {
    crate::feat::switch_proxy_node(group.name.as_str(), node, false).await
}

async fn load_view() -> tauri_plugin_mihomo::Result<ProxyViewV1> {
    let runtime = Config::runtime().await.latest_arc();
    crate::feat::proxy_view::load_proxy_view(
        runtime.config.as_ref(),
        crate::feat::selectable_proxies(),
        Handle::mihomo().get_proxy_providers(),
    )
    .await
}

async fn probe_delay(settings: &EffectiveSettings, node: &str, timeout_ms: u32) -> u32 {
    match Handle::mihomo()
        .delay_proxy_by_name(node, &settings.url, timeout_ms)
        .await
    {
        Ok(delay) => delay.delay,
        Err(err) => {
            logging!(warn, Type::Core, "connectivity probe failed for {node}: {err:#}");
            0
        }
    }
}

fn apply_settings(status: &mut ConnectivityStatus, settings: &EffectiveSettings) {
    status.enabled = settings.enabled;
    status.url = settings.url.clone();
    status.interval_seconds = settings.interval_seconds;
    status.latency_threshold_ms = settings.latency_threshold_ms;
    status.timeout_ms = settings.timeout_ms;
    status.backup_nodes = settings.backup_nodes.clone();
    status.use_main_list = settings.use_main_list;
}

fn finish_ok(status: &mut ConnectivityStatus, node: &str, delay: u32, action: &str) {
    status.last_action = action.into();
    status.message = format!("{node} is reachable ({delay} ms)");
    status.last_delay_ms = Some(delay);
    status.current_node = Some(node.to_owned());
    status.selected_node = Some(node.to_owned());
}

fn set_error(status: &mut ConnectivityStatus, message: impl std::fmt::Display) {
    status.last_action = "error".into();
    status.message = message.to_string();
    status.last_delay_ms = None;
    status.selected_node = None;
}

fn now_epoch_seconds() -> Option<i64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_secs()).ok())
}

const fn is_ok(delay_ms: u32, threshold_ms: u32) -> bool {
    delay_ms > 0 && delay_ms <= threshold_ms
}

fn select_group<'a>(view: &'a ProxyViewV1, configured: Option<&str>) -> Option<&'a ProxyGroupView> {
    let name = select_group_name_from_view(view, configured)?;
    view.groups.iter().find(|group| group.name.as_str() == name)
}

fn select_group_name_from_view(view: &ProxyViewV1, configured: Option<&str>) -> Option<String> {
    let groups: Vec<(String, String)> = view
        .groups
        .iter()
        .map(|group| (group.name.as_str().to_owned(), group.proxy_type.as_str().to_owned()))
        .collect();
    select_group_name(&groups, configured)
}

fn select_group_name(groups: &[(String, String)], configured: Option<&str>) -> Option<String> {
    if let Some(configured) = configured
        && let Some((name, _)) = groups.iter().find(|(name, _)| name == configured)
    {
        return Some(name.clone());
    }
    groups
        .iter()
        .find(|(_, proxy_type)| proxy_type.eq_ignore_ascii_case("selector"))
        .or_else(|| groups.first())
        .map(|(name, _)| name.clone())
}

fn main_list_nodes(group: &ProxyGroupView) -> Vec<String> {
    let mut seen = HashSet::new();
    group
        .members
        .iter()
        .filter_map(|member| match member {
            ProxyMemberRef::Node { name, .. } => {
                let name = name.as_str();
                if is_excluded_node(name) || !seen.insert(name) {
                    None
                } else {
                    Some(name.to_owned())
                }
            }
            _ => None,
        })
        .collect()
}

const fn is_excluded_node(name: &str) -> bool {
    name.eq_ignore_ascii_case("DIRECT") || name.eq_ignore_ascii_case("REJECT")
}

const fn rotation_period(len: usize) -> usize {
    if len <= 1 { 1 } else { 2 * len - 2 }
}

const fn rotation_index(len: usize, cursor: usize) -> usize {
    let period = rotation_period(len);
    let seq = cursor % period;
    if seq < len { seq } else { period - seq }
}

const fn next_cursor(len: usize, cursor: usize, steps: usize) -> usize {
    let period = rotation_period(len);
    (cursor % period + steps) % period
}

fn ordered_rotation(nodes: &[String], cursor: usize) -> Vec<&String> {
    let len = nodes.len();
    if len == 0 {
        return Vec::new();
    }
    let mut seq = cursor % rotation_period(len);
    (0..len)
        .map(|_| {
            let node = &nodes[rotation_index(len, seq)];
            seq = (seq + 1) % rotation_period(len);
            node
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use clash_verge_proxy_view::ProxyCapabilities;

    fn group(name: &str, members: &[&str]) -> ProxyGroupView {
        ProxyGroupView {
            name: name.into(),
            proxy_type: "Selector".into(),
            now: None,
            fixed: None,
            hidden: None,
            icon: None,
            test_url: None,
            history: Vec::new(),
            capabilities: ProxyCapabilities {
                udp: true,
                xudp: false,
                tfo: false,
                mptcp: false,
                smux: false,
            },
            members: members
                .iter()
                .map(|member| ProxyMemberRef::Node {
                    name: (*member).into(),
                    record_id: (*member).into(),
                })
                .collect(),
        }
    }

    fn probe(node: &str, delay_ms: u32, threshold: u32) -> ConnectivityProbe {
        ConnectivityProbe {
            node: node.into(),
            delay_ms,
            ok: is_ok(delay_ms, threshold),
        }
    }

    #[test]
    fn effective_settings_clamp_and_keep_backup_order() {
        let verge = IVerge {
            connectivity_check_interval_seconds: Some(1),
            connectivity_check_latency_threshold_ms: Some(1),
            connectivity_check_timeout_ms: Some(100_000),
            connectivity_backup_nodes: Some(vec!["B".into(), " ".into(), "A".into(), "B".into()]),
            ..IVerge::default()
        };
        let settings = EffectiveSettings::from_verge(&verge);
        assert_eq!(settings.interval_seconds, MIN_INTERVAL_SECONDS);
        assert_eq!(settings.latency_threshold_ms, MIN_LATENCY_THRESHOLD_MS);
        assert_eq!(settings.timeout_ms, MAX_TIMEOUT_MS);
        assert_eq!(settings.url, DEFAULT_URL);
        assert_eq!(settings.backup_nodes, ["B", "A", "B"]);
    }

    #[test]
    fn group_selection_prefers_configured_then_selector() {
        let groups = [
            ("Proxy".to_owned(), "Selector".to_owned()),
            (" DIRECT ".to_owned(), "Direct".to_owned()),
            ("Fallback".to_owned(), "Fallback".to_owned()),
        ];
        assert_eq!(select_group_name(&groups, Some("Fallback")), Some("Fallback".into()));
        assert_eq!(select_group_name(&groups, Some("Missing")), Some("Proxy".into()));
        assert_eq!(select_group_name(&groups, None), Some("Proxy".into()));
        assert_eq!(select_group_name(&[], None), None);
    }

    #[test]
    fn main_list_filters_builtin_and_group_members() {
        let mut node_group = group("Proxy", &["DIRECT", "A", "reject", "A", "B"]);
        node_group.members.push(ProxyMemberRef::Group { name: "Nested".into() });
        assert_eq!(main_list_nodes(&node_group), ["A", "B"]);
    }

    #[test]
    fn rotation_ping_pongs_and_advances_past_winner() {
        let nodes = vec!["A".to_owned(), "B".to_owned(), "C".to_owned()];
        let indexes: Vec<usize> = (0..6).map(|seq| rotation_index(nodes.len(), seq)).collect();
        assert_eq!(indexes, [0, 1, 2, 1, 0, 1]);
        let order: Vec<&str> = ordered_rotation(&nodes, 0).iter().map(|name| name.as_str()).collect();
        assert_eq!(order, ["A", "B", "C"]);
        let order: Vec<&str> = ordered_rotation(&nodes, 2).iter().map(|name| name.as_str()).collect();
        assert_eq!(order, ["C", "B", "A"]);
        let order: Vec<&str> = ordered_rotation(&nodes, 3).iter().map(|name| name.as_str()).collect();
        assert_eq!(order, ["B", "A", "B"]);
        assert_eq!(next_cursor(nodes.len(), 2, 1), 3);
        assert_eq!(rotation_index(nodes.len(), 3), 1);
        assert_eq!(next_cursor(nodes.len(), 2, 4), 2);
        assert_eq!(next_cursor(nodes.len(), 3, 2), 1);
        assert_eq!(next_cursor(1, 0, 1), 0);
        assert_eq!(next_cursor(0, 3, 0), 0);
        assert!(ordered_rotation(&[], 3).is_empty());
    }

    #[test]
    fn ranked_candidates_ignore_timeouts_and_pick_lowest_delay_with_rotation_tiebreak() {
        let probes = [
            probe("A", 0, 800),
            probe("B", 120, 800),
            probe("C", 60, 800),
            probe("D", 801, 800),
            probe("E", 60, 800),
        ];
        assert_eq!(
            ranked_candidates(&probes),
            [("C".into(), 60, 2), ("E".into(), 60, 4), ("B".into(), 120, 1)]
        );
        assert!(ranked_candidates(&[probe("A", 0, 800)]).is_empty());
        assert_eq!(
            failed_node_names(&probes),
            ["A", "D"].into_iter().collect::<HashSet<&str>>()
        );
    }

    #[test]
    fn status_defaults_match_contract() {
        let status = ConnectivityStatus::default();
        assert_eq!(status.url, DEFAULT_URL);
        assert_eq!(status.interval_seconds, 60);
        assert_eq!(status.latency_threshold_ms, 800);
        assert_eq!(status.timeout_ms, 5000);
        assert_eq!(status.last_action, "disabled");
    }
}
