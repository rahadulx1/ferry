use crate::AppState;
use ferry_core::{AddRequest, Settings};
use ferry_core::store::{DownloadRow, Queue};
use ferry_core::category::Category;
use serde::Deserialize;
use std::path::PathBuf;
use tauri::State;

type Res<T> = Result<T, String>;

fn e<E: std::fmt::Display>(err: E) -> String {
    err.to_string()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddArgs {
    pub url: String,
    pub referrer: Option<String>,
    pub file_name: Option<String>,
    pub dir: Option<String>,
    pub queue_id: Option<i64>,
    pub start: Option<bool>,
}

#[tauri::command]
pub async fn list_downloads(state: State<'_, AppState>) -> Res<Vec<DownloadRow>> {
    state.manager.list().await.map_err(e)
}

#[tauri::command]
pub async fn add_download(state: State<'_, AppState>, args: AddArgs) -> Res<i64> {
    state
        .manager
        .add(AddRequest {
            url: args.url,
            referrer: args.referrer,
            file_name: args.file_name,
            dir: args.dir.map(PathBuf::from),
            queue_id: args.queue_id,
            start: args.start.unwrap_or(true),
            ..Default::default()
        })
        .await
        .map_err(e)
}

#[tauri::command]
pub async fn pause(state: State<'_, AppState>, id: i64) -> Res<()> {
    state.manager.pause(id).await.map_err(e)
}

#[tauri::command]
pub async fn resume(state: State<'_, AppState>, id: i64) -> Res<()> {
    state.manager.resume(id).await.map_err(e)
}

#[tauri::command]
pub async fn pause_all(state: State<'_, AppState>) -> Res<()> {
    state.manager.pause_all().await.map_err(e)
}

#[tauri::command]
pub async fn remove(state: State<'_, AppState>, id: i64, delete_files: bool) -> Res<()> {
    state.manager.remove(id, delete_files).await.map_err(e)
}

#[tauri::command]
pub fn set_speed_limit(state: State<'_, AppState>, bps: u64) {
    state.manager.set_speed_limit(bps);
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.manager.settings()
}

/// Persists `settings.toml`; the speed limit applies immediately, other values on next start.
#[tauri::command]
pub fn set_settings(state: State<'_, AppState>, settings: Settings) -> Res<()> {
    settings.save(&state.data_dir.join("settings.toml")).map_err(e)?;
    state.manager.set_speed_limit(settings.speed_limit);
    Ok(())
}

#[tauri::command]
pub async fn list_categories(state: State<'_, AppState>) -> Res<Vec<Category>> {
    state.manager.store().categories().await.map_err(e)
}

#[tauri::command]
pub async fn list_queues(state: State<'_, AppState>) -> Res<Vec<Queue>> {
    state.manager.store().queues().await.map_err(e)
}

#[tauri::command]
pub async fn update_queue(state: State<'_, AppState>, queue: Queue) -> Res<()> {
    state.manager.store().update_queue(&queue).await.map_err(e)
}

#[tauri::command]
pub async fn create_queue(state: State<'_, AppState>, name: String, max_parallel: u32) -> Res<i64> {
    state.manager.store().create_queue(&name, max_parallel).await.map_err(e)
}

/// UI-only preferences (theme, language, sounds, ...) kept as a JSON blob beside the database.
#[tauri::command]
pub fn get_prefs(state: State<'_, AppState>) -> serde_json::Value {
    std::fs::read_to_string(state.data_dir.join("ui-prefs.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}))
}

#[tauri::command]
pub fn set_prefs(state: State<'_, AppState>, prefs: serde_json::Value) -> Res<()> {
    std::fs::write(state.data_dir.join("ui-prefs.json"), serde_json::to_vec_pretty(&prefs).map_err(e)?).map_err(e)
}

/// Open a file or folder with the OS default handler.
#[tauri::command]
pub fn open_path(app: tauri::AppHandle, path: String) -> Res<()> {
    #[allow(deprecated)]
    tauri_plugin_shell::ShellExt::shell(&app).open(path, None).map_err(e)
}
