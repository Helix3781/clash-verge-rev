use super::{CmdResult, StringifyErr as _};
use crate::core::connectivity_monitor::{
    ConnectivityCandidates, ConnectivityCheckResult, ConnectivityStatus, candidates, current_status, run_once,
};

#[tauri::command]
#[specta::specta]
pub async fn get_connectivity_check_status() -> CmdResult<ConnectivityStatus> {
    Ok(current_status().await)
}

#[tauri::command]
#[specta::specta]
pub async fn run_connectivity_check_now() -> CmdResult<ConnectivityCheckResult> {
    Ok(run_once().await)
}

#[tauri::command]
#[specta::specta]
pub async fn get_connectivity_candidates() -> CmdResult<ConnectivityCandidates> {
    candidates().await.stringify_err()
}
