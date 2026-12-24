use crate::config::{Config, IVerge};
use crate::core::CoreManager;
use crate::core::handle::Handle;
use crate::core::notify::handle::Handle as NotifyHandle;
use crate::process::AsyncHandler;
use chrono::Local;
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
const MIN_INTERVAL_SECONDS: u64 = 3;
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
    /// 目标代理组名称
    pub group_name: Option<String>,
    /// 代理组当前选中项，可能是嵌套代理组（例如「自动选择」）
    pub current_selection: Option<String>,
    /// 当前实际出口节点，已解析嵌套代理组（例如「美国01-hy2」）
    pub current_node: Option<String>,
    /// 从目标组到实际出口节点的完整路径
    pub node_path: Vec<String>,
    /// 最近一次由监控器选定的具体节点
    pub selected_node: Option<String>,
    pub last_delay_ms: Option<u32>,
    pub last_checked_at: Option<i64>,
    pub last_action: String,
    pub message: String,
    /// 最近一次逐节点探测结果（定时任务与「立即检测」都会持久化）
    pub last_probed: Vec<ConnectivityProbe>,
    /// 最近一次检测的逐行日志
    pub last_logs: Vec<String>,
    /// 通过延迟阈值的排名第一候选节点
    pub best_candidate: Option<String>,
    pub best_delay_ms: Option<u32>,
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
            current_selection: None,
            current_node: None,
            node_path: Vec::new(),
            selected_node: None,
            last_delay_ms: None,
            last_checked_at: None,
            last_action: "disabled".into(),
            message: "定时测联通未启用".into(),
            last_probed: Vec::new(),
            last_logs: Vec::new(),
            best_candidate: None,
            best_delay_ms: None,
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
    /// 探测阶段：current / backup / main
    pub stage: String,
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
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter(|node| !node.trim().is_empty())
            .map(|node| node.as_str().to_owned())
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
        status.last_action = if settings.enabled { "ready" } else { "disabled" }.into();
        status.message = if settings.enabled {
            format!(
                "定时测联通已启用，每 {} 秒检测一次，等待首次检测",
                settings.interval_seconds
            )
        } else {
            "定时测联通未启用".into()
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
    let (probed, logs) = execute_check(&settings, &mut status).await;
    status.running = false;
    status.last_checked_at = now_epoch_seconds();
    status.last_probed = probed.clone();
    status.last_logs = logs;
    *STATUS.lock() = status.clone();
    emit_status(&status);
    ConnectivityCheckResult { status, probed }
}

fn push_log(logs: &mut Vec<String>, line: impl Into<String>) {
    logs.push(format!("[{}] {}", Local::now().format("%H:%M:%S"), line.into()));
}

fn format_probe(probe: &ConnectivityProbe, settings: &EffectiveSettings) -> String {
    if probe.ok {
        format!("联通 · {} ms", probe.delay_ms)
    } else if probe.delay_ms == 0 {
        format!("探测失败 / 超时（阈值 {} ms）", settings.latency_threshold_ms)
    } else {
        format!(
            "延迟过高 · {} ms（阈值 {} ms）",
            probe.delay_ms, settings.latency_threshold_ms
        )
    }
}

fn format_ranking(candidates: &[(String, u32, usize)]) -> String {
    if candidates.is_empty() {
        return "无可用候选".into();
    }
    candidates
        .iter()
        .take(10)
        .enumerate()
        .map(|(rank, (node, delay, _))| format!("#{} {node} ({delay} ms)", rank + 1))
        .collect::<Vec<_>>()
        .join("，")
}

/// 解析代理组当前选中项：当 `now` 指向另一个代理组（如「自动选择」URLTest）时，
/// 继续向下追踪到实际出口叶子节点，返回 `(实际出口节点, 完整路径)`。
fn resolve_effective_node(view: &ProxyViewV1, group: &ProxyGroupView) -> (Option<String>, Vec<String>) {
    let mut path = vec![group.name.as_str().to_owned()];
    let mut seen: HashSet<&str> = HashSet::new();
    seen.insert(group.name.as_str());
    let mut current = group.now.as_deref().filter(|name| !name.is_empty());
    while let Some(name) = current {
        if !seen.insert(name) {
            break;
        }
        path.push(name.to_owned());
        match view.groups.iter().find(|candidate| candidate.name.as_str() == name) {
            Some(nested) => {
                current = nested.now.as_deref().filter(|next| !next.is_empty());
            }
            None => return (Some(name.to_owned()), path),
        }
    }
    (None, path)
}

fn apply_selected_path(
    status: &mut ConnectivityStatus,
    selection: Option<&str>,
    effective: Option<&str>,
    path: Vec<String>,
) {
    status.current_selection = selection.map(str::to_owned);
    status.current_node = effective.map(str::to_owned);
    status.node_path = path;
}

async fn execute_check(
    settings: &EffectiveSettings,
    status: &mut ConnectivityStatus,
) -> (Vec<ConnectivityProbe>, Vec<String>) {
    let deadline = Instant::now() + ROUND_BUDGET;
    let mut probed = Vec::new();
    let mut logs = Vec::new();
    push_log(
        &mut logs,
        format!(
            "开始检测 · 测试地址 {} · 延迟阈值 {} ms · 超时 {} ms",
            settings.url, settings.latency_threshold_ms, settings.timeout_ms
        ),
    );
    let view = match load_view().await {
        Ok(view) => view,
        Err(err) => {
            set_error(status, format_args!("加载代理视图失败：{err:#}"));
            push_log(&mut logs, format!("检测失败：{}", status.message));
            return (probed, logs);
        }
    };
    let Some(group) = select_group(&view, settings.main_group.as_deref()) else {
        set_error(status, "没有可用的选择器代理组");
        push_log(&mut logs, format!("检测失败：{}", status.message));
        return (probed, logs);
    };
    status.group_name = Some(group.name.as_str().to_owned());
    let main_nodes = main_list_nodes(group);
    let current_selection = group.now.as_deref().filter(|name| !name.is_empty()).map(str::to_owned);
    let (effective_node, node_path) = resolve_effective_node(&view, group);
    apply_selected_path(
        status,
        current_selection.as_deref(),
        effective_node.as_deref(),
        node_path,
    );
    status.selected_node = effective_node.clone();
    push_log(
        &mut logs,
        format!(
            "目标代理组 {} · 当前选中 {} · 实际出口 {}",
            group.name.as_str(),
            current_selection.as_deref().unwrap_or("未知"),
            effective_node.as_deref().unwrap_or("未知")
        ),
    );

    let current_result = check_current(settings, effective_node.as_deref(), deadline, &mut probed).await;
    match &current_result {
        Some((_, _, probe)) => push_log(
            &mut logs,
            format!("当前出口 {}：{}", probe.node, format_probe(probe, settings)),
        ),
        None => push_log(
            &mut logs,
            format!(
                "当前出口 {}：无法探测（阈值 {} ms）",
                effective_node.as_deref().unwrap_or("未知"),
                settings.latency_threshold_ms
            ),
        ),
    }

    // 每次检测都完整探测全部已勾选备用节点，保证日志逐节点列出延迟和排名。
    let mut seen_backup = HashSet::new();
    let backup_order: Vec<&str> = ordered_rotation(&settings.backup_nodes, status.rotation_cursor)
        .into_iter()
        .map(String::as_str)
        .filter(|node| seen_backup.insert(*node))
        .collect();
    push_log(&mut logs, format!("备用节点探测（共 {} 个）：", backup_order.len()));
    let backup_probes = probe_batch(settings, &backup_order, "backup", deadline).await;
    for (index, probe) in backup_probes.iter().enumerate() {
        push_log(
            &mut logs,
            format!("  {}. {}：{}", index + 1, probe.node, format_probe(probe, settings)),
        );
    }
    probed.extend(backup_probes.iter().cloned());
    let candidates = ranked_candidates(&backup_probes);
    status.best_candidate = candidates.first().map(|(node, _, _)| node.clone());
    status.best_delay_ms = candidates.first().map(|(_, delay, _)| *delay);
    push_log(&mut logs, format!("备用候选排名：{}", format_ranking(&candidates)));

    if let Some((delay, node, _)) = current_result {
        finish_ok(status, &node, delay, "ok");
        status.message = format!(
            "当前出口 {node} 联通（{delay} ms），无需切换；备用排名第一：{}",
            status
                .best_candidate
                .as_deref()
                .map_or_else(|| "无".into(), str::to_owned)
        );
        push_log(&mut logs, format!("最终选择：{node}（当前出口联通，无需切换）"));
        return (probed, logs);
    }

    let fallback_steps = candidates.first().map_or(1, |(_, _, step)| step + 1);
    if let Some((winner, delay, step)) = switch_first_available(group, &candidates, "switched", status, &mut logs).await
    {
        status.rotation_cursor = next_cursor(settings.backup_nodes.len(), status.rotation_cursor, step + 1);
        status.current_selection = Some(winner.clone());
        status.current_node = Some(winner.clone());
        status.node_path = vec![group.name.as_str().to_owned(), winner.clone()];
        status.message = format!("当前出口不可用，已切换至备用节点 {winner}（{delay} ms）");
        push_log(
            &mut logs,
            format!("最终选择：{winner}（{delay} ms，当前出口不可用，切换至备用最优）"),
        );
        return (probed, logs);
    }
    status.rotation_cursor = next_cursor(settings.backup_nodes.len(), status.rotation_cursor, fallback_steps);
    push_log(&mut logs, "备用节点全部不可用，尝试主列表兜底");

    if settings.use_main_list {
        let known_failed = failed_node_names(&probed);
        let main_order: Vec<&str> = main_nodes
            .iter()
            .map(String::as_str)
            .filter(|node| effective_node.as_deref() != Some(*node) && !known_failed.contains(*node))
            .collect();
        push_log(
            &mut logs,
            format!("主列表兜底探测（待探测 {} 个节点）：", main_order.len()),
        );
        let main_probes = probe_batch(settings, &main_order, "main", deadline).await;
        for (index, probe) in main_probes.iter().enumerate() {
            push_log(
                &mut logs,
                format!("  {}. {}：{}", index + 1, probe.node, format_probe(probe, settings)),
            );
        }
        probed.extend(main_probes.iter().cloned());
        let candidates = ranked_candidates(&main_probes);
        push_log(&mut logs, format!("主列表候选排名：{}", format_ranking(&candidates)));
        if let Some((winner, delay, _)) =
            switch_first_available(group, &candidates, "main_list_switched", status, &mut logs).await
        {
            status.current_selection = Some(winner.clone());
            status.current_node = Some(winner.clone());
            status.node_path = vec![group.name.as_str().to_owned(), winner.clone()];
            status.message = format!("备用节点全部不可用，已从主列表切换至 {winner}（{delay} ms）");
            push_log(&mut logs, format!("最终选择：{winner}（{delay} ms，来自主列表兜底）"));
            return (probed, logs);
        }
    } else {
        push_log(&mut logs, "未启用主列表兜底");
    }

    disable_clash(status, &mut logs).await;
    (probed, logs)
}

async fn check_current(
    settings: &EffectiveSettings,
    current_node: Option<&str>,
    deadline: Instant,
    probed: &mut Vec<ConnectivityProbe>,
) -> Option<(u32, String, ConnectivityProbe)> {
    let node = current_node?;
    let probe = probe_one(settings, node, "current", &HashSet::new(), deadline).await;
    let result = probe.ok.then(|| (probe.delay_ms, probe.node.clone(), probe.clone()));
    probed.push(probe);
    result
}

async fn probe_batch(
    settings: &EffectiveSettings,
    nodes: &[&str],
    stage: &str,
    deadline: Instant,
) -> Vec<ConnectivityProbe> {
    let mut probes = Vec::with_capacity(nodes.len());
    let empty = HashSet::new();
    for chunk in nodes.chunks(MAX_CONCURRENT_PROBES) {
        let batch = chunk
            .iter()
            .map(|node| Box::pin(probe_one(settings, node, stage, &empty, deadline)));
        probes.extend(join_all(batch).await);
    }
    probes
}

async fn probe_one(
    settings: &EffectiveSettings,
    node: &str,
    stage: &str,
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
        stage: stage.to_owned(),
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
    logs: &mut Vec<String>,
) -> Option<(String, u32, usize)> {
    for (node, delay, step) in candidates {
        match switch_node(group, node).await {
            Ok(()) => {
                finish_ok(status, node, *delay, action);
                return Some((node.clone(), *delay, *step));
            }
            Err(err) => {
                logging!(warn, Type::Core, "failed to switch to {node}: {err:#}");
                push_log(logs, format!("切换至 {node} 失败：{err:#}"));
            }
        }
    }
    None
}

async fn disable_clash(status: &mut ConnectivityStatus, logs: &mut Vec<String>) {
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
                None => "所有节点均不可用：已关闭系统代理 / TUN 并停止 Clash 内核".into(),
                Some(err) => format!("所有节点均不可用：已停止 Clash 内核（系统代理 / TUN 关闭失败：{err}）"),
            };
            push_log(logs, format!("最终选择：无可用节点 · {}", status.message));
        }
        Err(err) => {
            set_error(
                status,
                format_args!("停止 Clash 失败：{err:#}；系统代理 / TUN 补丁结果：{patch_error:?}"),
            );
            push_log(logs, format!("最终选择：无 · {}", status.message));
        }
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
    status.message = format!("{node} 联通（{delay} ms）");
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
            stage: "backup".into(),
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
        assert!(status.last_probed.is_empty());
        assert!(status.last_logs.is_empty());
        assert!(status.node_path.is_empty());
    }

    #[test]
    fn resolve_effective_node_follows_nested_groups_and_avoids_cycles() {
        use clash_verge_proxy_view::{ProxyViewOrderSource, ProxyViewProviderState};
        use std::collections::BTreeMap;

        let make_selector = || {
            let mut item = group("飞鸟云", &["自动选择", "美国01-hy2"]);
            item.now = Some("自动选择".into());
            item
        };
        let make_urltest = |now: &str| {
            let mut item = group("自动选择", &["美国01-hy2", "美国01"]);
            item.proxy_type = "URLTest".into();
            item.now = Some(now.into());
            item
        };
        let view = ProxyViewV1 {
            schema_version: 1,
            order_source: ProxyViewOrderSource::Runtime,
            provider_state: ProxyViewProviderState::Ready,
            global: None,
            direct: None,
            groups: vec![make_selector(), make_urltest("美国01-hy2")],
            records: BTreeMap::new(),
            standalone: Vec::new(),
            providers: Vec::new(),
        };
        assert_eq!(
            resolve_effective_node(&view, &view.groups[0]),
            (
                Some("美国01-hy2".into()),
                vec!["飞鸟云".into(), "自动选择".into(), "美国01-hy2".into()]
            )
        );

        let cycle_view = ProxyViewV1 {
            groups: vec![make_selector(), make_urltest("飞鸟云")],
            ..view
        };
        assert_eq!(
            resolve_effective_node(&cycle_view, &cycle_view.groups[0]),
            (None, vec!["飞鸟云".into(), "自动选择".into()])
        );
    }

    #[test]
    fn format_ranking_lists_lowest_delay_first() {
        let probes = [probe("A", 300, 800), probe("B", 120, 800), probe("C", 60, 800)];
        let candidates = ranked_candidates(&probes);
        assert_eq!(
            format_ranking(&candidates),
            "#1 C (60 ms)，#2 B (120 ms)，#3 A (300 ms)"
        );
        assert_eq!(format_ranking(&[]), "无可用候选");
    }
}
