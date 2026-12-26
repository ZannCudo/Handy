//! The floating captions window. It is hidden rather than destroyed, so what
//! was typed into it and where it sat survive closing it.

use log::{error, warn};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindow};
use tauri_plugin_store::StoreExt;

use crate::settings::{get_settings, LiveDictationSettings, SETTINGS_STORE_PATH};

pub const LABEL: &str = "live_captions";

/// Its own store key: moving the window must not rewrite the settings.
const BOUNDS_KEY: &str = "live_captions_bounds";
const DEFAULT_SIZE: (f64, f64) = (640.0, 180.0);
const MIN_SIZE: (f64, f64) = (240.0, 72.0);

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Bounds {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// Shows the window, creating it on first use. Returns at once: a window
/// can't be built from inside a menu or command handler on Windows.
pub fn show(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let window = match app.get_webview_window(LABEL) {
            Some(window) => window,
            None => match create(&app) {
                Ok(window) => window,
                Err(e) => {
                    error!("Failed to create the live captions window: {e}");
                    return;
                }
            },
        };
        if let Err(e) = window.unminimize().and_then(|()| window.show()) {
            error!("Failed to show the live captions window: {e}");
        }
    });
}

pub fn hide(app: &AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    save_bounds(app);
    if let Err(e) = window.hide() {
        warn!("Failed to hide the live captions window: {e}");
    }
}

/// Remembers where the window is, for the next launch.
pub fn save_bounds(app: &AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    // A hidden or minimized window can report a meaningless position.
    if !window.is_visible().unwrap_or(false) || window.is_minimized().unwrap_or(true) {
        return;
    }
    let (Ok(scale), Ok(position), Ok(size)) = (
        window.scale_factor(),
        window.outer_position(),
        window.inner_size(),
    ) else {
        return;
    };
    let position = position.to_logical::<f64>(scale);
    let size = size.to_logical::<f64>(scale);
    let bounds = Bounds {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
    };
    match app.store(crate::portable::store_path(SETTINGS_STORE_PATH)) {
        Ok(store) => store.set(BOUNDS_KEY, serde_json::json!(bounds)),
        Err(e) => warn!("Failed to save the captions window position: {e}"),
    }
}

/// The saved bounds, if their top edge is still on a connected screen.
fn saved_bounds(app: &AppHandle) -> Option<Bounds> {
    let store = app
        .store(crate::portable::store_path(SETTINGS_STORE_PATH))
        .ok()?;
    let bounds: Bounds = serde_json::from_value(store.get(BOUNDS_KEY)?).ok()?;
    let reachable = app.available_monitors().ok()?.iter().any(|monitor| {
        let scale = monitor.scale_factor();
        let position = monitor.position().to_logical::<f64>(scale);
        let size = monitor.size().to_logical::<f64>(scale);
        let middle = bounds.x + bounds.width / 2.0;
        middle >= position.x
            && middle < position.x + size.width
            && bounds.y >= position.y - 8.0
            && bounds.y < position.y + size.height - 32.0
    });
    reachable.then_some(bounds)
}

/// Where captions usually sit: low on the primary screen, centred.
fn default_position(app: &AppHandle) -> Option<(f64, f64)> {
    let monitor = app.primary_monitor().ok()??;
    let scale = monitor.scale_factor();
    let position = monitor.position().to_logical::<f64>(scale);
    let size = monitor.size().to_logical::<f64>(scale);
    Some((
        position.x + (size.width - DEFAULT_SIZE.0) / 2.0,
        position.y + size.height - DEFAULT_SIZE.1 - 96.0,
    ))
}

/// The Windows build number; `None` elsewhere. Windows 11 starts at 22000.
fn windows_build() -> Option<u64> {
    if !cfg!(target_os = "windows") {
        return None;
    }
    match tauri_plugin_os::version() {
        tauri_plugin_os::Version::Semantic(_, _, build) => Some(build),
        _ => None,
    }
}

fn create(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let settings = get_settings(app).live_dictation;
    let window = tauri::WebviewWindowBuilder::new(
        app,
        LABEL,
        WebviewUrl::App("src/captions/index.html".into()),
    )
    .title("Handy Live Captions")
    .inner_size(DEFAULT_SIZE.0, DEFAULT_SIZE.1)
    .min_inner_size(MIN_SIZE.0, MIN_SIZE.1)
    .decorations(false)
    .transparent(true)
    .resizable(true)
    .maximizable(false)
    // Windows 10 frames an undecorated window that has a shadow in white.
    .shadow(windows_build().is_none_or(|build| build >= 22_000))
    .always_on_top(settings.always_on_top)
    .visible_on_all_workspaces(true)
    .accept_first_mouse(true)
    .focused(false)
    .visible(false);
    let window = window.build()?;

    if let Some(bounds) = saved_bounds(app) {
        window.set_size(LogicalSize::new(bounds.width, bounds.height))?;
        window.set_position(LogicalPosition::new(bounds.x, bounds.y))?;
    } else if let Some((x, y)) = default_position(app) {
        window.set_position(LogicalPosition::new(x, y))?;
    }
    apply_blur(&window, settings.blur);
    Ok(window)
}

/// Applies the window-level part of the settings.
pub fn apply(app: &AppHandle, settings: &LiveDictationSettings) {
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    if let Err(e) = window.set_always_on_top(settings.always_on_top) {
        warn!("Failed to set the captions window on top: {e}");
    }
    apply_blur(&window, settings.blur);
}

/// The frosted glass behind the window. Linux compositors offer apps no
/// standard way to ask for it, so there the window is only translucent.
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn apply_blur(window: &WebviewWindow, blur: bool) {
    use tauri::window::{Effect, EffectState, EffectsBuilder};

    let effects = blur.then(|| {
        EffectsBuilder::new()
            .effect(if cfg!(target_os = "macos") {
                Effect::HudWindow
            } else if windows_build().is_some_and(|build| build < 22_621) {
                // Acrylic lags badly while a window is dragged or resized
                // on Windows 10 and early Windows 11.
                Effect::Blur
            } else {
                Effect::Acrylic
            })
            .state(EffectState::Active)
            .radius(12.0)
            .build()
    });
    if let Err(e) = window.set_effects(effects) {
        warn!("Failed to set the captions window blur: {e}");
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn apply_blur(_window: &WebviewWindow, _blur: bool) {}
