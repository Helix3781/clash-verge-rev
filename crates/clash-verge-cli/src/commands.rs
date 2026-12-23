use crate::mihomo::{self, MihomoAction};
use anyhow::{Context as _, Result, bail};
use clap::{Arg, ArgAction, ArgMatches, Command, value_parser};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const DOMAINS: &[&str] = &[
    "app", "system", "config", "clash", "profile", "proxy", "dns", "service", "backup", "unlock", "update", "network",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind {
    Text,
    Bool,
    Json,
    StringList,
}

#[derive(Debug, Clone, Copy)]
pub struct ParamSpec {
    pub name: &'static str,
    pub kind: ParamKind,
    pub required: bool,
    pub description: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct CommandSpec {
    pub name: &'static str,
    pub domain: &'static str,
    pub description: &'static str,
    pub params: &'static [ParamSpec],
}

#[derive(Debug, Clone)]
pub struct GlobalOptions {
    pub json: bool,
    pub args: Option<Value>,
    pub timeout_secs: Option<u64>,
    pub instance_file: Option<String>,
    pub mihomo_server: Option<String>,
    pub mihomo_secret: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Execution {
    Bridge {
        command: String,
        args: Value,
    },
    Mihomo {
        action: &'static MihomoAction,
        args: Value,
    },
    RawMihomo {
        method: String,
        path: String,
        body: Option<Value>,
    },
}

const NO_PARAMS: &[ParamSpec] = &[];

const P_REQUEST: &[ParamSpec] = &[ParamSpec {
    name: "request",
    kind: ParamKind::Json,
    required: true,
    description: "Listener probe request object",
}];
const P_SETTINGS: &[ParamSpec] = &[ParamSpec {
    name: "settings",
    kind: ParamKind::Json,
    required: true,
    description: "Proxy port settings object",
}];
const P_TAILSCALE_SETTINGS: &[ParamSpec] = &[ParamSpec {
    name: "settings",
    kind: ParamKind::Json,
    required: true,
    description: "Tailscale settings object",
}];
const P_VERSION: &[ParamSpec] = &[ParamSpec {
    name: "version",
    kind: ParamKind::Text,
    required: true,
    description: "Target app version",
}];
const P_FORCE: &[ParamSpec] = &[ParamSpec {
    name: "force",
    kind: ParamKind::Bool,
    required: false,
    description: "Force upgrade even when up to date",
}];
const P_CLASH_CORE: &[ParamSpec] = &[ParamSpec {
    name: "clashCore",
    kind: ParamKind::Text,
    required: true,
    description: "Clash core identifier",
}];
const P_PAYLOAD_JSON: &[ParamSpec] = &[ParamSpec {
    name: "payload",
    kind: ParamKind::Json,
    required: true,
    description: "Clash configuration mapping",
}];
const P_PAYLOAD_TEXT: &[ParamSpec] = &[ParamSpec {
    name: "payload",
    kind: ParamKind::Text,
    required: true,
    description: "Clash mode name",
}];
const P_PROXY_CHAIN: &[ParamSpec] = &[
    ParamSpec {
        name: "profileUid",
        kind: ParamKind::Text,
        required: true,
        description: "Profile UID",
    },
    ParamSpec {
        name: "groupNames",
        kind: ParamKind::StringList,
        required: true,
        description: "Proxy group names",
    },
    ParamSpec {
        name: "action",
        kind: ParamKind::Json,
        required: true,
        description: "Chain action object or string",
    },
];
const P_SWITCH_NODE: &[ParamSpec] = &[
    ParamSpec {
        name: "groupName",
        kind: ParamKind::Text,
        required: true,
        description: "Proxy group name",
    },
    ParamSpec {
        name: "proxyName",
        kind: ParamKind::Text,
        required: true,
        description: "Proxy node name",
    },
    ParamSpec {
        name: "unfix",
        kind: ParamKind::Bool,
        required: false,
        description: "Clear fixed selection",
    },
];
const P_DNS_CONFIG: &[ParamSpec] = &[ParamSpec {
    name: "dnsConfig",
    kind: ParamKind::Json,
    required: true,
    description: "DNS configuration mapping",
}];
const P_APPLY: &[ParamSpec] = &[ParamSpec {
    name: "apply",
    kind: ParamKind::Bool,
    required: false,
    description: "Enable or disable DNS configuration",
}];
const P_DNS_OVERRIDE: &[ParamSpec] = &[
    ParamSpec {
        name: "profileUid",
        kind: ParamKind::Text,
        required: true,
        description: "Profile UID",
    },
    ParamSpec {
        name: "enabled",
        kind: ParamKind::Bool,
        required: false,
        description: "Enable DNS override",
    },
    ParamSpec {
        name: "confirmation",
        kind: ParamKind::Text,
        required: false,
        description: "Confirmation token",
    },
];
const P_PATCH_VERGE: &[ParamSpec] = &[ParamSpec {
    name: "payload",
    kind: ParamKind::Json,
    required: true,
    description: "Verge configuration patch object",
}];
const P_URL: &[ParamSpec] = &[ParamSpec {
    name: "url",
    kind: ParamKind::Text,
    required: true,
    description: "Target URL",
}];
const P_ICON_FILE: &[ParamSpec] = &[
    ParamSpec {
        name: "path",
        kind: ParamKind::Text,
        required: true,
        description: "Source icon path",
    },
    ParamSpec {
        name: "iconInfo",
        kind: ParamKind::Json,
        required: true,
        description: "Icon metadata object",
    },
];
const P_ICON_CACHE: &[ParamSpec] = &[
    ParamSpec {
        name: "url",
        kind: ParamKind::Text,
        required: true,
        description: "Icon URL",
    },
    ParamSpec {
        name: "name",
        kind: ParamKind::Text,
        required: true,
        description: "Icon cache name",
    },
];
const P_PROFILES_PATCH: &[ParamSpec] = &[ParamSpec {
    name: "profiles",
    kind: ParamKind::Json,
    required: true,
    description: "Profile selection object",
}];
const P_INDEX: &[ParamSpec] = &[ParamSpec {
    name: "index",
    kind: ParamKind::Text,
    required: true,
    description: "Profile index or UID",
}];
const P_PATCH_PROFILE: &[ParamSpec] = &[
    ParamSpec {
        name: "index",
        kind: ParamKind::Text,
        required: true,
        description: "Profile index or UID",
    },
    ParamSpec {
        name: "profile",
        kind: ParamKind::Json,
        required: true,
        description: "Profile patch object",
    },
];
const P_CREATE_PROFILE: &[ParamSpec] = &[
    ParamSpec {
        name: "item",
        kind: ParamKind::Json,
        required: true,
        description: "Profile creation object",
    },
    ParamSpec {
        name: "fileData",
        kind: ParamKind::Json,
        required: false,
        description: "Optional inline profile data",
    },
];
const P_IMPORT_PROFILE: &[ParamSpec] = &[
    ParamSpec {
        name: "url",
        kind: ParamKind::Text,
        required: true,
        description: "Subscription URL",
    },
    ParamSpec {
        name: "option",
        kind: ParamKind::Json,
        required: false,
        description: "Profile options object",
    },
];
const P_REORDER_PROFILE: &[ParamSpec] = &[
    ParamSpec {
        name: "activeId",
        kind: ParamKind::Text,
        required: true,
        description: "Dragged profile UID",
    },
    ParamSpec {
        name: "overId",
        kind: ParamKind::Text,
        required: true,
        description: "Target profile UID",
    },
];
const P_UPDATE_PROFILE: &[ParamSpec] = &[
    ParamSpec {
        name: "index",
        kind: ParamKind::Text,
        required: true,
        description: "Profile index or UID",
    },
    ParamSpec {
        name: "option",
        kind: ParamKind::Json,
        required: false,
        description: "Update options object",
    },
];
const P_SAVE_PROFILE_FILE: &[ParamSpec] = &[
    ParamSpec {
        name: "index",
        kind: ParamKind::Text,
        required: true,
        description: "Profile index or UID",
    },
    ParamSpec {
        name: "fileData",
        kind: ParamKind::Json,
        required: false,
        description: "File contents",
    },
];
const P_UID: &[ParamSpec] = &[ParamSpec {
    name: "uid",
    kind: ParamKind::Text,
    required: true,
    description: "Profile UID",
}];
const P_FILENAME: &[ParamSpec] = &[ParamSpec {
    name: "filename",
    kind: ParamKind::Text,
    required: true,
    description: "Backup filename",
}];
const P_SOURCE: &[ParamSpec] = &[ParamSpec {
    name: "source",
    kind: ParamKind::Text,
    required: true,
    description: "Backup source path",
}];
const P_EXPORT_BACKUP: &[ParamSpec] = &[
    ParamSpec {
        name: "filename",
        kind: ParamKind::Text,
        required: true,
        description: "Backup filename",
    },
    ParamSpec {
        name: "destination",
        kind: ParamKind::Text,
        required: true,
        description: "Destination path",
    },
];
const P_WEBDAV_CONFIG: &[ParamSpec] = &[
    ParamSpec {
        name: "url",
        kind: ParamKind::Text,
        required: true,
        description: "WebDAV URL",
    },
    ParamSpec {
        name: "username",
        kind: ParamKind::Text,
        required: true,
        description: "WebDAV username",
    },
    ParamSpec {
        name: "password",
        kind: ParamKind::Text,
        required: true,
        description: "WebDAV password",
    },
];
const P_UNLOCK_ITEM: &[ParamSpec] = &[ParamSpec {
    name: "name",
    kind: ParamKind::Text,
    required: true,
    description: "Media unlock item name",
}];

pub const IPC_COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "get_system_info",
        domain: "app",
        description: "Get operating system name and version",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "get_app_uptime",
        domain: "app",
        description: "Get app uptime in milliseconds",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "export_diagnostic_info",
        domain: "app",
        description: "Export diagnostic information",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "get_system_hostname",
        domain: "app",
        description: "Get system hostname",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "get_app_dir",
        domain: "app",
        description: "Get the app data directory",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "open_app_dir",
        domain: "app",
        description: "Open the app data directory",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "open_logs_dir",
        domain: "app",
        description: "Open the logs directory",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "open_core_dir",
        domain: "app",
        description: "Open the core directory",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "restart_app",
        domain: "app",
        description: "Restart the application",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "exit_app",
        domain: "app",
        description: "Exit the application",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "open_devtools",
        domain: "app",
        description: "Open developer tools",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "copy_icon_file",
        domain: "app",
        description: "Copy an icon file into the icon cache",
        params: P_ICON_FILE,
    },
    CommandSpec {
        name: "download_icon_cache",
        domain: "app",
        description: "Download an icon into the cache",
        params: P_ICON_CACHE,
    },
    CommandSpec {
        name: "get_verge_config",
        domain: "config",
        description: "Get Verge application configuration",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "patch_verge_config",
        domain: "config",
        description: "Patch Verge application configuration",
        params: P_PATCH_VERGE,
    },
    CommandSpec {
        name: "get_runtime_config",
        domain: "config",
        description: "Get the generated runtime configuration",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "get_runtime_yaml",
        domain: "config",
        description: "Get the runtime YAML text",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "get_runtime_logs",
        domain: "config",
        description: "Get runtime validation logs",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "get_clash_logs",
        domain: "config",
        description: "Get recent Clash core logs",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "take_discarded_keys_notice",
        domain: "config",
        description: "Take the discarded configuration keys notice",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "patch_clash_config",
        domain: "config",
        description: "Patch the Clash configuration",
        params: P_PAYLOAD_JSON,
    },
    CommandSpec {
        name: "change_clash_core",
        domain: "config",
        description: "Switch the active Clash core",
        params: P_CLASH_CORE,
    },
    CommandSpec {
        name: "get_clash_info",
        domain: "clash",
        description: "Get Clash core ports, controller address and secret",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "get_clash_mode",
        domain: "clash",
        description: "Get the saved Clash mode",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "patch_clash_mode",
        domain: "clash",
        description: "Set the Clash mode",
        params: P_PAYLOAD_TEXT,
    },
    CommandSpec {
        name: "restart_core",
        domain: "clash",
        description: "Restart the Clash core",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "copy_clash_env",
        domain: "clash",
        description: "Copy Clash proxy environment variables",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "invoke_uwp_tool",
        domain: "clash",
        description: "Invoke the UWP loopback exemption tool",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "sync_runtime_providers",
        domain: "clash",
        description: "Synchronize runtime providers",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "take_core_fallback_notice",
        domain: "clash",
        description: "Take the core fallback notice",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "get_profiles",
        domain: "profile",
        description: "Get all profiles and the current selection",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "enhance_profiles",
        domain: "profile",
        description: "Rebuild and validate enhanced profiles",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "patch_profiles_config",
        domain: "profile",
        description: "Select the active profile",
        params: P_PROFILES_PATCH,
    },
    CommandSpec {
        name: "view_profile",
        domain: "profile",
        description: "Activate a profile by index",
        params: P_INDEX,
    },
    CommandSpec {
        name: "patch_profile",
        domain: "profile",
        description: "Patch profile metadata",
        params: P_PATCH_PROFILE,
    },
    CommandSpec {
        name: "create_profile",
        domain: "profile",
        description: "Create a local profile",
        params: P_CREATE_PROFILE,
    },
    CommandSpec {
        name: "import_profile",
        domain: "profile",
        description: "Import a subscription profile from URL",
        params: P_IMPORT_PROFILE,
    },
    CommandSpec {
        name: "reorder_profile",
        domain: "profile",
        description: "Reorder profiles",
        params: P_REORDER_PROFILE,
    },
    CommandSpec {
        name: "update_profile",
        domain: "profile",
        description: "Update a profile",
        params: P_UPDATE_PROFILE,
    },
    CommandSpec {
        name: "delete_profile",
        domain: "profile",
        description: "Delete a profile",
        params: P_INDEX,
    },
    CommandSpec {
        name: "read_profile_file",
        domain: "profile",
        description: "Read a profile file",
        params: P_INDEX,
    },
    CommandSpec {
        name: "save_profile_file",
        domain: "profile",
        description: "Save a profile file",
        params: P_SAVE_PROFILE_FILE,
    },
    CommandSpec {
        name: "get_next_update_time",
        domain: "profile",
        description: "Get the next scheduled update time for a profile",
        params: P_UID,
    },
    CommandSpec {
        name: "get_proxy_view",
        domain: "proxy",
        description: "Get the structured proxy view",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "switch_proxy_node",
        domain: "proxy",
        description: "Select a proxy node in a group",
        params: P_SWITCH_NODE,
    },
    CommandSpec {
        name: "set_proxy_chain",
        domain: "proxy",
        description: "Configure proxy chains for a profile",
        params: P_PROXY_CHAIN,
    },
    CommandSpec {
        name: "get_auto_proxy",
        domain: "proxy",
        description: "Get auto proxy configuration",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "save_dns_config",
        domain: "dns",
        description: "Save DNS configuration",
        params: P_DNS_CONFIG,
    },
    CommandSpec {
        name: "apply_dns_config",
        domain: "dns",
        description: "Apply or disable DNS configuration",
        params: P_APPLY,
    },
    CommandSpec {
        name: "set_dns_override",
        domain: "dns",
        description: "Set DNS override for a profile",
        params: P_DNS_OVERRIDE,
    },
    CommandSpec {
        name: "take_dns_override_notice",
        domain: "dns",
        description: "Take the DNS override notice",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "get_dns_config_content",
        domain: "dns",
        description: "Get the DNS configuration content",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "validate_dns_config",
        domain: "dns",
        description: "Validate the DNS configuration",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "install_service",
        domain: "service",
        description: "Install the Clash Verge service",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "uninstall_service",
        domain: "service",
        description: "Uninstall the Clash Verge service",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "reinstall_service",
        domain: "service",
        description: "Reinstall the Clash Verge service",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "repair_service",
        domain: "service",
        description: "Repair the Clash Verge service",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "continue_with_sidecar",
        domain: "service",
        description: "Continue running the core as a sidecar",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "get_runtime_state",
        domain: "service",
        description: "Get the core and service runtime state",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "get_pending_failures",
        domain: "service",
        description: "Get pending system proxy failures",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "get_sidecar_failure",
        domain: "service",
        description: "Get the sidecar failure snapshot",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "get_core_startup_error",
        domain: "service",
        description: "Get the last core startup error",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "entry_lightweight_mode",
        domain: "service",
        description: "Enter lightweight mode",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "take_service_fallback_notice",
        domain: "service",
        description: "Take the service fallback notice",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "take_service_repair_notice",
        domain: "service",
        description: "Take the service repair notice",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "take_service_owner_notice",
        domain: "service",
        description: "Take the service owner notice",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "create_local_backup",
        domain: "backup",
        description: "Create a local backup",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "list_local_backup",
        domain: "backup",
        description: "List local backups",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "delete_local_backup",
        domain: "backup",
        description: "Delete a local backup",
        params: P_FILENAME,
    },
    CommandSpec {
        name: "restore_local_backup",
        domain: "backup",
        description: "Restore a local backup",
        params: P_FILENAME,
    },
    CommandSpec {
        name: "import_local_backup",
        domain: "backup",
        description: "Import a local backup",
        params: P_SOURCE,
    },
    CommandSpec {
        name: "export_local_backup",
        domain: "backup",
        description: "Export a local backup",
        params: P_EXPORT_BACKUP,
    },
    CommandSpec {
        name: "create_webdav_backup",
        domain: "backup",
        description: "Create a WebDAV backup",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "save_webdav_config",
        domain: "backup",
        description: "Save WebDAV backup credentials",
        params: P_WEBDAV_CONFIG,
    },
    CommandSpec {
        name: "list_webdav_backup",
        domain: "backup",
        description: "List WebDAV backups",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "delete_webdav_backup",
        domain: "backup",
        description: "Delete a WebDAV backup",
        params: P_FILENAME,
    },
    CommandSpec {
        name: "restore_webdav_backup",
        domain: "backup",
        description: "Restore a WebDAV backup",
        params: P_FILENAME,
    },
    CommandSpec {
        name: "get_unlock_items",
        domain: "unlock",
        description: "Get media unlock items",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "check_media_unlock",
        domain: "unlock",
        description: "Run all media unlock checks",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "check_media_unlock_item",
        domain: "unlock",
        description: "Run one media unlock check",
        params: P_UNLOCK_ITEM,
    },
    CommandSpec {
        name: "install_update",
        domain: "update",
        description: "Install an application update",
        params: P_VERSION,
    },
    CommandSpec {
        name: "cancel_update_download",
        domain: "update",
        description: "Cancel an update download",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "upgrade_clash_core",
        domain: "update",
        description: "Upgrade the Clash core",
        params: P_FORCE,
    },
    CommandSpec {
        name: "is_clash_core_installed",
        domain: "update",
        description: "Check whether a Clash core is installed",
        params: P_CLASH_CORE,
    },
    CommandSpec {
        name: "download_clash_core",
        domain: "update",
        description: "Download a Clash core",
        params: P_CLASH_CORE,
    },
    CommandSpec {
        name: "cancel_clash_core_download",
        domain: "update",
        description: "Cancel a Clash core download",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "get_sys_proxy",
        domain: "network",
        description: "Get system proxy settings",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "save_proxy_ports",
        domain: "network",
        description: "Save proxy port settings",
        params: P_SETTINGS,
    },
    CommandSpec {
        name: "probe_listener",
        domain: "network",
        description: "Probe a listener address for conflicts",
        params: P_REQUEST,
    },
    CommandSpec {
        name: "tailscale_route_conflicts",
        domain: "network",
        description: "Check Tailscale route conflicts",
        params: P_TAILSCALE_SETTINGS,
    },
    CommandSpec {
        name: "test_delay",
        domain: "network",
        description: "Test network delay to a URL",
        params: P_URL,
    },
    CommandSpec {
        name: "get_network_interfaces",
        domain: "network",
        description: "Get network interface names",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "get_network_interfaces_info",
        domain: "network",
        description: "Get detailed network interface information",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "get_embedded_server_port",
        domain: "network",
        description: "Get the embedded command server port",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "get_connectivity_check_status",
        domain: "network",
        description: "Get scheduled connectivity check status",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "run_connectivity_check_now",
        domain: "network",
        description: "Run a connectivity check immediately",
        params: NO_PARAMS,
    },
    CommandSpec {
        name: "get_connectivity_candidates",
        domain: "network",
        description: "Get connectivity check candidate groups and nodes",
        params: NO_PARAMS,
    },
];

pub fn command_by_name(name: &str) -> Option<&'static CommandSpec> {
    let normalized = normalize_command(name);
    IPC_COMMANDS.iter().find(|spec| spec.name == normalized)
}

pub fn normalize_command(name: &str) -> String {
    name.replace('-', "_")
}

pub fn to_snake_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 2);
    for ch in name.chars() {
        if ch.is_ascii_uppercase() {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else if ch == '-' {
            out.push('_');
        } else {
            out.push(ch);
        }
    }
    out
}

pub fn kebab_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 2);
    for ch in name.chars() {
        if ch.is_ascii_uppercase() {
            if !out.is_empty() && !out.ends_with('-') {
                out.push('-');
            }
            out.push(ch.to_ascii_lowercase());
        } else if ch == '_' {
            out.push('-');
        } else {
            out.push(ch);
        }
    }
    out
}

pub fn global_options(matches: &ArgMatches) -> Result<GlobalOptions> {
    let mut current = matches;
    while let Some((_, sub)) = current.subcommand() {
        current = sub;
    }
    let args: Option<Value> = match current.get_one::<String>("args") {
        Some(raw) => Some(serde_json::from_str(raw).context("--args must be a JSON object")?),
        None => None,
    };
    if let Some(args) = &args
        && !args.is_object()
    {
        bail!("--args must be a JSON object");
    }
    let timeout_secs = current
        .get_one::<String>("timeout")
        .map(|raw| raw.parse::<u64>())
        .transpose()
        .context("--timeout must be a positive integer")?;
    Ok(GlobalOptions {
        json: current.get_flag("json"),
        args,
        timeout_secs,
        instance_file: current.get_one::<String>("instance-file").cloned(),
        mihomo_server: current.get_one::<String>("mihomo-server").cloned(),
        mihomo_secret: current.get_one::<String>("mihomo-secret").cloned(),
    })
}

pub fn cli_command() -> Command {
    let mut root = Command::new("clash-verge-cli")
        .about("Command-line and MCP interface for Clash Verge Rev")
        .arg(
            Arg::new("json")
                .long("json")
                .global(true)
                .action(ArgAction::SetTrue)
                .help("Print machine-readable JSON output"),
        )
        .arg(
            Arg::new("args")
                .long("args")
                .global(true)
                .value_parser(value_parser!(String))
                .help("Extra or overriding JSON arguments object"),
        )
        .arg(
            Arg::new("timeout")
                .long("timeout")
                .global(true)
                .value_parser(value_parser!(String))
                .help("HTTP request timeout in seconds"),
        )
        .arg(
            Arg::new("instance-file")
                .long("instance-file")
                .global(true)
                .value_parser(value_parser!(String))
                .help("Override path to singleton-instance.json"),
        )
        .arg(
            Arg::new("mihomo-server")
                .long("mihomo-server")
                .global(true)
                .value_parser(value_parser!(String))
                .help("Override mihomo external controller address"),
        )
        .arg(
            Arg::new("mihomo-secret")
                .long("mihomo-secret")
                .global(true)
                .value_parser(value_parser!(String))
                .help("Override mihomo external controller secret"),
        );

    for domain in DOMAINS {
        let mut group = Command::new(*domain)
            .about(format!("{domain} commands"))
            .subcommand_required(true)
            .arg_required_else_help(true);
        for spec in IPC_COMMANDS.iter().filter(|spec| spec.domain == *domain) {
            group = group.subcommand(spec_command(spec));
        }
        group = add_shortcuts(group, domain);
        root = root.subcommand(group);
    }

    root.subcommand(
        Command::new("mihomo")
            .about("Direct mihomo REST API commands")
            .subcommand_required(true)
            .arg_required_else_help(true)
            .subcommands(mihomo::cli_commands())
            .subcommand(
                Command::new("request")
                    .about("Send an arbitrary request to the mihomo REST API")
                    .arg(
                        Arg::new("method")
                            .value_parser(value_parser!(String))
                            .required(true)
                            .help("HTTP method"),
                    )
                    .arg(
                        Arg::new("path")
                            .value_parser(value_parser!(String))
                            .required(true)
                            .help("Request path starting with /"),
                    )
                    .arg(
                        Arg::new("body")
                            .long("body")
                            .value_parser(value_parser!(String))
                            .help("JSON request body"),
                    ),
            ),
    )
    .subcommand(
        Command::new("commands")
            .visible_alias("invoke")
            .about("Invoke any app IPC command by name")
            .arg(
                Arg::new("command")
                    .value_parser(value_parser!(String))
                    .required(true)
                    .help("IPC command name"),
            ),
    )
    .subcommand(Command::new("mcp").about("Run the stdio JSON-RPC 2.0 MCP server"))
}

fn spec_command(spec: &CommandSpec) -> Command {
    let mut cmd = Command::new(kebab_case(spec.name)).about(spec.description);
    for param in spec.params {
        let mut arg = Arg::new(param.name)
            .long(kebab_case(param.name))
            .help(param.description)
            .required(param.required);
        match param.kind {
            ParamKind::Bool => {
                arg = arg.action(ArgAction::SetTrue);
            }
            ParamKind::StringList => {
                arg = arg.action(ArgAction::Append).value_parser(value_parser!(String));
            }
            ParamKind::Text | ParamKind::Json => {
                arg = arg.value_parser(value_parser!(String));
            }
        }
        cmd = cmd.arg(arg);
    }
    cmd
}

fn add_shortcuts(group: Command, domain: &str) -> Command {
    match domain {
        "clash" => group
            .subcommand(
                Command::new("mode")
                    .about("Read or change Clash mode")
                    .subcommand_required(true)
                    .arg_required_else_help(true)
                    .subcommand(Command::new("get").about("Get the saved Clash mode"))
                    .subcommand(
                        Command::new("set").about("Set the Clash mode").arg(
                            Arg::new("mode")
                                .value_parser(value_parser!(String))
                                .required(true)
                                .help("rule, direct, or global"),
                        ),
                    ),
            )
            .subcommand(Command::new("info").about("Get Clash core info"))
            .subcommand(Command::new("rules").about("Get mihomo rules")),
        "profile" => group
            .subcommand(Command::new("list").about("List profiles"))
            .subcommand(
                Command::new("select").about("Select a profile").arg(
                    Arg::new("uid")
                        .value_parser(value_parser!(String))
                        .required(true)
                        .help("Profile UID"),
                ),
            )
            .subcommand(
                Command::new("import")
                    .about("Import a subscription profile")
                    .arg(
                        Arg::new("url")
                            .value_parser(value_parser!(String))
                            .required(true)
                            .help("Subscription URL"),
                    )
                    .arg(
                        Arg::new("option")
                            .long("option")
                            .value_parser(value_parser!(String))
                            .help("Profile options JSON"),
                    ),
            )
            .subcommand(
                Command::new("update")
                    .about("Update a profile")
                    .arg(
                        Arg::new("index")
                            .value_parser(value_parser!(String))
                            .required(true)
                            .help("Profile index or UID"),
                    )
                    .arg(
                        Arg::new("option")
                            .long("option")
                            .value_parser(value_parser!(String))
                            .help("Update options JSON"),
                    ),
            )
            .subcommand(
                Command::new("delete").about("Delete a profile").arg(
                    Arg::new("index")
                        .value_parser(value_parser!(String))
                        .required(true)
                        .help("Profile index or UID"),
                ),
            )
            .subcommand(
                Command::new("create")
                    .about("Create a local profile")
                    .arg(
                        Arg::new("name")
                            .value_parser(value_parser!(String))
                            .required(true)
                            .help("Profile name"),
                    )
                    .arg(
                        Arg::new("type")
                            .long("type")
                            .value_parser(value_parser!(String))
                            .help("Profile type"),
                    )
                    .arg(
                        Arg::new("url")
                            .long("url")
                            .value_parser(value_parser!(String))
                            .help("Profile URL"),
                    )
                    .arg(
                        Arg::new("file-data")
                            .long("file-data")
                            .value_parser(value_parser!(String))
                            .help("Inline profile data"),
                    ),
            ),
        "proxy" => group
            .subcommand(
                Command::new("select")
                    .about("Select a proxy node in a group")
                    .arg(
                        Arg::new("group")
                            .value_parser(value_parser!(String))
                            .required(true)
                            .help("Proxy group name"),
                    )
                    .arg(
                        Arg::new("proxy")
                            .value_parser(value_parser!(String))
                            .required(true)
                            .help("Proxy node name"),
                    )
                    .arg(
                        Arg::new("unfix")
                            .long("unfix")
                            .action(ArgAction::SetTrue)
                            .help("Clear fixed selection"),
                    ),
            )
            .subcommand(Command::new("view").about("Get the structured proxy view")),
        "service" => group
            .subcommand(Command::new("status").about("Get the core and service runtime state"))
            .subcommand(Command::new("install").about("Install the service"))
            .subcommand(Command::new("uninstall").about("Uninstall the service"))
            .subcommand(Command::new("reinstall").about("Reinstall the service"))
            .subcommand(Command::new("repair").about("Repair the service")),
        "dns" => group
            .subcommand(Command::new("get").about("Get DNS configuration content"))
            .subcommand(Command::new("validate").about("Validate DNS configuration")),
        "backup" => group
            .subcommand(Command::new("create").about("Create a local backup"))
            .subcommand(Command::new("list").about("List local backups")),
        "network" => group
            .subcommand(Command::new("sys").about("Get system proxy settings"))
            .subcommand(Command::new("interfaces").about("Get network interface names"))
            .subcommand(Command::new("connectivity-status").about("Get scheduled connectivity check status"))
            .subcommand(Command::new("connectivity-check").about("Run a connectivity check immediately"))
            .subcommand(
                Command::new("connectivity-candidates").about("Get connectivity check candidate groups and nodes"),
            ),
        _ => group,
    }
}

pub fn execution(matches: &ArgMatches) -> Result<Option<Execution>> {
    let Some((name, sub)) = matches.subcommand() else {
        return Ok(None);
    };
    let globals = global_options(matches)?;
    match name {
        "mcp" => Ok(None),
        "commands" => {
            let command = sub.get_one::<String>("command").context("missing command name")?;
            Ok(Some(Execution::Bridge {
                command: normalize_command(command),
                args: globals.args.unwrap_or_else(|| json!({})),
            }))
        }
        "mihomo" => mihomo::execution(sub, &globals),
        domain if DOMAINS.contains(&domain) => domain_execution(domain, sub, &globals),
        _ => bail!("unknown command group: {name}"),
    }
}

fn domain_execution(domain: &str, sub: &ArgMatches, globals: &GlobalOptions) -> Result<Option<Execution>> {
    let Some((name, args_matches)) = sub.subcommand() else {
        return Ok(None);
    };
    if let Some(shortcut) = shortcut_execution(domain, name, args_matches)? {
        return Ok(Some(merge_overrides(shortcut, globals)?));
    }
    let spec = command_by_name(name).with_context(|| format!("unknown {domain} command: {name}"))?;
    let args = spec_args(spec, args_matches)?;
    Ok(Some(merge_overrides(
        Execution::Bridge {
            command: spec.name.to_owned(),
            args,
        },
        globals,
    )?))
}

fn shortcut_execution(domain: &str, name: &str, args: &ArgMatches) -> Result<Option<Execution>> {
    let result = match (domain, name) {
        ("clash", "info") => Some(bridge("get_clash_info", json!({}))),
        ("clash", "rules") => Some(mihomo_action("rules", json!({}))?),
        ("clash", "mode") => match args.subcommand() {
            Some(("get", _)) => Some(bridge("get_clash_mode", json!({}))),
            Some(("set", sub)) => {
                let mode = sub.get_one::<String>("mode").context("missing mode")?;
                Some(bridge("patch_clash_mode", json!({ "payload": mode })))
            }
            _ => None,
        },
        ("profile", "list") => Some(bridge("get_profiles", json!({}))),
        ("profile", "select") => {
            let uid = args.get_one::<String>("uid").context("missing uid")?;
            Some(bridge(
                "patch_profiles_config",
                json!({ "profiles": { "current": uid } }),
            ))
        }
        ("profile", "import") => {
            let url = args.get_one::<String>("url").context("missing url")?;
            let option = parse_optional_json(args.get_one::<String>("option"), "option")?;
            Some(bridge("import_profile", json!({ "url": url, "option": option })))
        }
        ("profile", "update") => {
            let index = args.get_one::<String>("index").context("missing index")?;
            let option = parse_optional_json(args.get_one::<String>("option"), "option")?;
            Some(bridge("update_profile", json!({ "index": index, "option": option })))
        }
        ("profile", "delete") => {
            let index = args.get_one::<String>("index").context("missing index")?;
            Some(bridge("delete_profile", json!({ "index": index })))
        }
        ("profile", "create") => {
            let name = args.get_one::<String>("name").context("missing name")?;
            let mut item = serde_json::Map::new();
            item.insert("name".to_owned(), json!(name));
            item.insert(
                "type".to_owned(),
                json!(
                    args.get_one::<String>("type")
                        .cloned()
                        .unwrap_or_else(|| "local".to_owned())
                ),
            );
            if let Some(url) = args.get_one::<String>("url") {
                item.insert("url".to_owned(), json!(url));
            }
            let file_data = parse_optional_json(args.get_one::<String>("file-data"), "file-data")?;
            Some(bridge("create_profile", json!({ "item": item, "fileData": file_data })))
        }
        ("proxy", "view") => Some(bridge("get_proxy_view", json!({}))),
        ("proxy", "select") => {
            let group = args.get_one::<String>("group").context("missing group")?;
            let proxy = args.get_one::<String>("proxy").context("missing proxy")?;
            Some(bridge(
                "switch_proxy_node",
                json!({ "groupName": group, "proxyName": proxy, "unfix": args.get_flag("unfix") }),
            ))
        }
        ("service", "status") => Some(bridge("get_runtime_state", json!({}))),
        ("service", "install") => Some(bridge("install_service", json!({}))),
        ("service", "uninstall") => Some(bridge("uninstall_service", json!({}))),
        ("service", "reinstall") => Some(bridge("reinstall_service", json!({}))),
        ("service", "repair") => Some(bridge("repair_service", json!({}))),
        ("dns", "get") => Some(bridge("get_dns_config_content", json!({}))),
        ("dns", "validate") => Some(bridge("validate_dns_config", json!({}))),
        ("backup", "create") => Some(bridge("create_local_backup", json!({}))),
        ("backup", "list") => Some(bridge("list_local_backup", json!({}))),
        ("network", "sys") => Some(bridge("get_sys_proxy", json!({}))),
        ("network", "interfaces") => Some(bridge("get_network_interfaces", json!({}))),
        ("network", "connectivity-status") => Some(bridge("get_connectivity_check_status", json!({}))),
        ("network", "connectivity-check") => Some(bridge("run_connectivity_check_now", json!({}))),
        ("network", "connectivity-candidates") => Some(bridge("get_connectivity_candidates", json!({}))),
        _ => None,
    };
    Ok(result)
}

fn bridge(command: &str, args: Value) -> Execution {
    Execution::Bridge {
        command: command.to_owned(),
        args,
    }
}

fn mihomo_action(name: &str, args: Value) -> Result<Execution> {
    Ok(Execution::Mihomo {
        action: mihomo::action_by_name(name)?,
        args,
    })
}

pub fn merge_overrides(execution: Execution, globals: &GlobalOptions) -> Result<Execution> {
    let Some(overrides) = &globals.args else {
        return Ok(execution);
    };
    match execution {
        Execution::Bridge { command, mut args } => {
            merge_objects(&mut args, overrides)?;
            Ok(Execution::Bridge { command, args })
        }
        Execution::Mihomo { action, mut args } => {
            merge_objects(&mut args, overrides)?;
            Ok(Execution::Mihomo { action, args })
        }
        Execution::RawMihomo { method, path, body } => {
            let mut object = body.unwrap_or_else(|| json!({}));
            merge_objects(&mut object, overrides)?;
            Ok(Execution::RawMihomo {
                method,
                path,
                body: Some(object),
            })
        }
    }
}

fn merge_objects(target: &mut Value, overrides: &Value) -> Result<()> {
    let Some(target_map) = target.as_object_mut() else {
        bail!("command arguments must be a JSON object");
    };
    let Some(override_map) = overrides.as_object() else {
        bail!("--args must be a JSON object");
    };
    for (key, value) in override_map {
        target_map.insert(key.clone(), value.clone());
    }
    Ok(())
}

pub fn spec_args(spec: &CommandSpec, matches: &ArgMatches) -> Result<Value> {
    let mut map = BTreeMap::new();
    for param in spec.params {
        let value = match param.kind {
            ParamKind::Bool => Some(json!(matches.get_flag(param.name))),
            ParamKind::Text => matches.get_one::<String>(param.name).map(|raw| json!(raw)),
            ParamKind::Json => matches
                .get_one::<String>(param.name)
                .map(|raw| parse_json_value(raw, param.name))
                .transpose()?,
            ParamKind::StringList => matches
                .get_many::<String>(param.name)
                .map(|items| json!(items.cloned().collect::<Vec<_>>())),
        };
        if let Some(value) = value {
            map.insert(param.name.to_owned(), value);
        }
    }
    Ok(Value::Object(map.into_iter().collect()))
}

pub fn build_mcp_args(spec: &CommandSpec, arguments: &Value) -> Result<Value> {
    let Some(input) = arguments.as_object() else {
        bail!("arguments must be a JSON object");
    };
    let mut result = input.clone();
    for param in spec.params {
        let value = input.get(param.name);
        match (param.required, value) {
            (true, None) => bail!("missing required argument `{}`", param.name),
            (false, None) => {
                if param.kind == ParamKind::Bool {
                    result.insert(param.name.to_owned(), json!(false));
                }
            }
            (_, Some(value)) => {
                if !matches_type(param.kind, value) {
                    bail!("argument `{}` has the wrong type", param.name);
                }
            }
        }
    }
    Ok(Value::Object(result))
}

fn matches_type(kind: ParamKind, value: &Value) -> bool {
    match kind {
        ParamKind::Text => value.is_string(),
        ParamKind::Bool => value.is_boolean(),
        ParamKind::Json => true,
        ParamKind::StringList => value.is_array() && value.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
    }
}

fn parse_optional_json(raw: Option<&String>, name: &str) -> Result<Value> {
    match raw {
        Some(text) => parse_json_value(text, name),
        None => Ok(Value::Null),
    }
}

fn parse_json_value(raw: &str, name: &str) -> Result<Value> {
    serde_json::from_str(raw).with_context(|| format!("{name} must be valid JSON"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_commands_have_unique_names() {
        let mut names = std::collections::HashSet::new();
        assert_eq!(IPC_COMMANDS.len(), 97);
        for spec in IPC_COMMANDS {
            assert!(names.insert(spec.name), "duplicate command {}", spec.name);
            assert!(DOMAINS.contains(&spec.domain));
        }
    }

    #[test]
    fn kebab_case_converts_camel_and_snake() {
        assert_eq!(kebab_case("get_clash_info"), "get-clash-info");
        assert_eq!(kebab_case("clashCore"), "clash-core");
    }
}
