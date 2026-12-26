use std::sync::Arc;

use tauri::{AppHandle, Emitter, State};

use crate::live_dictation::capture::{self, AudioSource};
use crate::live_dictation::{
    window, LiveDictationManager, LiveDictationPreview, LiveDictationSnapshot,
};
use crate::settings::{get_settings, write_settings, LiveDictationSettings};

#[tauri::command]
#[specta::specta]
pub fn get_live_dictation_snapshot(
    manager: State<'_, Arc<LiveDictationManager>>,
) -> LiveDictationSnapshot {
    manager.snapshot()
}

/// What Start would do with the current settings.
#[tauri::command]
#[specta::specta]
pub fn preview_live_dictation(
    manager: State<'_, Arc<LiveDictationManager>>,
) -> LiveDictationPreview {
    manager.preview()
}

#[tauri::command]
#[specta::specta]
pub async fn list_live_dictation_sources() -> Result<Vec<AudioSource>, String> {
    tauri::async_runtime::spawn_blocking(capture::list_sources)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn start_live_dictation(
    manager: State<'_, Arc<LiveDictationManager>>,
) -> Result<(), String> {
    manager.start();
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn stop_live_dictation(
    manager: State<'_, Arc<LiveDictationManager>>,
) -> Result<(), String> {
    manager.stop();
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn clear_live_dictation(manager: State<'_, Arc<LiveDictationManager>>) {
    manager.clear();
}

/// Synchronous so that quick changes, a dragged slider say, are saved in the
/// order they were made.
#[tauri::command]
#[specta::specta]
pub fn change_live_dictation_settings(
    app: AppHandle,
    manager: State<'_, Arc<LiveDictationManager>>,
    settings: LiveDictationSettings,
) -> Result<(), String> {
    let new = settings.normalized();
    let mut all = get_settings(&app);
    let old = std::mem::replace(&mut all.live_dictation, new.clone());
    if old == new {
        return Ok(());
    }
    write_settings(&app, all);

    if (old.always_on_top, old.blur) != (new.always_on_top, new.blur) {
        window::apply(&app, &new);
    }
    let session_changed = old.source_id != new.source_id
        || old.model_id != new.model_id
        || old.language != new.language
        || old.output_language != new.output_language;
    if session_changed {
        manager.restart_if_running();
    }
    let _ = app.emit(
        "settings-changed",
        serde_json::json!({ "setting": "live_dictation", "value": new }),
    );
    Ok(())
}

/// Restarts a running session so it picks up a setting it shares with
/// dictation, such as Hardware Acceleration.
#[tauri::command]
#[specta::specta]
pub async fn restart_live_dictation(
    manager: State<'_, Arc<LiveDictationManager>>,
) -> Result<(), String> {
    manager.restart_if_running();
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn show_live_captions(app: AppHandle) {
    window::show(&app);
}

#[tauri::command]
#[specta::specta]
pub fn hide_live_captions(app: AppHandle) {
    window::hide(&app);
}
