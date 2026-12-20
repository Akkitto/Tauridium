//! Service creation, activation, geometry, suspension and closure.

use super::creation::Creation;
use super::storage::sandbox_for_service;
use super::webview::{create_service_webview, DarkSettings};
use crate::{
    app_settings::performance::PerformanceMode, download_toast, reposition_active, service_menu,
    window_chrome, AppState, MAX_SIDEBAR_W, MIN_RUNTIME_SIDEBAR_W,
};
use std::{collections::HashSet, sync::atomic::Ordering};
use tauri::{AppHandle, Emitter, EventTarget, LogicalPosition, LogicalSize, Manager, State, Wry};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ServiceViewRequest {
    service_id: String,
    recipe_id: String,
    custom_url: Option<String>,
    team: Option<String>,
    user_agent_pref: Option<String>,
    #[serde(default)]
    open_links_externally: bool,
    workspace_id: Option<String>,
    dark: Option<DarkSettings>,
}

// Logical rectangle for the service area: everything to the right of the sidebar.
pub(crate) fn service_rect(
    win: &tauri::window::Window<Wry>,
    sidebar_w: f64,
) -> Result<(LogicalPosition<f64>, LogicalSize<f64>), String> {
    #[cfg(target_os = "linux")]
    let phys = win
        .app_handle()
        .get_webview("main")
        .ok_or("Main webview is unavailable")?
        .size()
        .map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "linux"))]
    let phys = win.inner_size().map_err(|e| e.to_string())?;
    let scale = win.scale_factor().map_err(|e| e.to_string())?;
    let w = phys.width as f64 / scale;
    let h = phys.height as f64 / scale;
    let top = window_chrome::content_top(win.app_handle());
    Ok((
        LogicalPosition::new(sidebar_w, top),
        LogicalSize::new((w - sidebar_w).max(0.0), (h - top).max(0.0)),
    ))
}

pub(crate) fn service_toast_overlay_script(
    message: &str,
    duration_ms: u64,
) -> Result<String, String> {
    let encoded = serde_json::to_string(message)
        .map_err(|error| format!("Unable to encode service overlay toast: {error}"))?;
    let duration_ms = duration_ms.clamp(500, 10_000);
    Ok(format!(
        r#"(function(message,duration){{
  try {{
    var previous = document.getElementById('__tauridium-toast-overlay');
    if (previous) previous.remove();
    var host = document.createElement('div');
    host.id = '__tauridium-toast-overlay';
    host.style.cssText = 'all:initial!important;position:fixed!important;z-index:2147483647!important;left:50%!important;bottom:24px!important;transform:translateX(-50%)!important;pointer-events:none!important;';
    var shadow = host.attachShadow({{mode:'closed'}});
    var toast = document.createElement('div');
    toast.setAttribute('role', 'status');
    toast.style.cssText = 'all:initial;box-sizing:border-box;display:block;max-width:min(520px,calc(100vw - 32px));padding:10px 14px;border:1px solid rgba(255,255,255,.18);border-radius:9px;background:#20242b;color:#f6f7f9;box-shadow:0 10px 34px rgba(0,0,0,.42);font:13px/1.4 system-ui,-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif;overflow-wrap:anywhere;';
    toast.textContent = String(message || '');
    shadow.appendChild(toast);
    (document.documentElement || document.body).appendChild(host);
    window.setTimeout(function(){{ if (host && host.isConnected) host.remove(); }}, duration);
  }} catch(e){{}}
}})({encoded},{duration_ms});"#
    ))
}

pub(super) fn hide_inactive_on_windows(state: &AppState) -> bool {
    cfg!(windows)
        && PerformanceMode::from_settings(&state.settings.lock().unwrap())
            == PerformanceMode::Performance
}

pub(super) fn park_service(webview: &tauri::Webview, hidden: bool, size: Option<LogicalSize<f64>>) {
    if hidden {
        let _ = webview.hide();
        return;
    }
    let _ = webview.set_position(LogicalPosition::new(-30000.0, 0.0));
    if let Some(size) = size {
        let _ = webview.set_size(size);
    }
    let _ = webview.show();
}

#[cfg(windows)]
pub(crate) fn refresh_inactive_service_visibility(app: &AppHandle, state: &AppState) {
    let hidden = hide_inactive_on_windows(state);
    let active = state.active.lock().unwrap().clone();
    let created: Vec<_> = state.created.lock().unwrap().iter().cloned().collect();
    for sid in created {
        if active.as_deref() != Some(sid.as_str()) {
            if let Some(webview) = app.get_webview(&format!("svc-{sid}")) {
                park_service(
                    &webview,
                    hidden || super::suspension::windows::hide_inactive(state, &sid),
                    None,
                );
            }
        }
    }
    super::suspension::windows::refresh(app);
}

pub(super) fn activate_service_webview(
    app: &AppHandle,
    state: &AppState,
    service_id: &str,
    pos: LogicalPosition<f64>,
    size: LogicalSize<f64>,
) -> bool {
    let hidden = hide_inactive_on_windows(state);
    let created: Vec<String> = if hidden {
        // Only the previous and requested services can change visibility.
        // Other loaded views are already hidden in Performance mode.
        let mut affected = Vec::with_capacity(2);
        if let Some(previous) = state.active.lock().unwrap().as_ref() {
            if previous != service_id {
                affected.push(previous.clone());
            }
        }
        if state.created.lock().unwrap().contains(service_id) {
            affected.push(service_id.to_owned());
        }
        affected
    } else {
        state.created.lock().unwrap().iter().cloned().collect()
    };
    let mut activated = false;
    for sid in created {
        if let Some(wv) = app.get_webview(&format!("svc-{sid}")) {
            if sid == service_id {
                #[cfg(windows)]
                super::suspension::windows::activate(&wv);
                let _ = wv.set_position(pos);
                let _ = wv.set_size(size);
                let _ = wv.show();
                let _ = wv.set_focus();
                activated = true;
            } else {
                #[cfg(windows)]
                let hidden = hidden || super::suspension::windows::hide_inactive(state, &sid);
                park_service(&wv, hidden, Some(size));
            }
        }
    }
    if activated {
        *state.active.lock().unwrap() = Some(service_id.to_string());
        state.badges.refresh_view(service_id, None);
        download_toast::restack(app);
        service_menu::restack(app);
    }
    #[cfg(windows)]
    super::suspension::windows::refresh(app);
    activated
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum PreloadOutcome {
    Complete,
    Deferred,
}

fn window_exposed(window: &tauri::Window) -> bool {
    window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(true)
}

pub(crate) fn publish_preload_exposure(window: &tauri::Window) {
    let exposed = window_exposed(window);
    let app = window.app_handle();
    let state = app.state::<AppState>();
    if state.preload_exposed.swap(exposed, Ordering::Relaxed) != exposed {
        if exposed {
            service_menu::schedule_prewarm(app);
        }
        #[cfg(windows)]
        super::suspension::windows::refresh(app);
        let _ = app.emit_to(
            EventTarget::webview("main"),
            "service-preload-exposure",
            exposed,
        );
    }
}

pub(super) fn automatic_preload_blocked(
    state: &AppState,
    window: &tauri::Window,
    service_id: &str,
) -> Option<PreloadOutcome> {
    if !state.known_services.lock().unwrap().contains(service_id) {
        return Some(PreloadOutcome::Complete);
    }
    #[cfg(windows)]
    if state.hibernated.lock().unwrap().contains(service_id) {
        return Some(PreloadOutcome::Complete);
    }
    let settings = state.settings.lock().unwrap();
    if PerformanceMode::from_settings(&settings) == PerformanceMode::Performance
        || settings
            .get("preloadServices")
            .and_then(serde_json::Value::as_bool)
            != Some(true)
    {
        return Some(PreloadOutcome::Complete);
    }
    drop(settings);
    (!window_exposed(window)).then_some(PreloadOutcome::Deferred)
}

#[tauri::command]
pub(crate) async fn show_service(
    app: AppHandle,
    state: State<'_, AppState>,
    request: ServiceViewRequest,
) -> Result<(), String> {
    let service_id = &request.service_id;
    let win = app.get_window("main").ok_or("Main window not found")?;
    let creation = state.creations.begin(service_id);
    // Record the new intent before waiting for a preload of this service.
    *state.desired_active.lock().unwrap() = Some(service_id.clone());
    state.download_workspaces.lock().unwrap().insert(
        service_id.clone(),
        request
            .workspace_id
            .clone()
            .filter(|id| !id.trim().is_empty()),
    );
    let _turn = creation.wait_turn().await;
    if !creation.is_current()
        || state.desired_active.lock().unwrap().as_deref() != Some(service_id.as_str())
    {
        return Ok(());
    }

    let sw = *state.sidebar_w.lock().unwrap();
    let (pos, size) = service_rect(&win, sw)?;
    let exists = state.created.lock().unwrap().contains(service_id);
    if !exists {
        create_requested_webview(&state, &win, &request, &creation, false, size).await?;
    }

    if creation.is_current()
        && state.desired_active.lock().unwrap().as_deref() == Some(service_id.as_str())
    {
        let _ = activate_service_webview(&app, &state, service_id, pos, size);
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn preload_service(
    app: AppHandle,
    state: State<'_, AppState>,
    request: ServiceViewRequest,
    explicit_reload: Option<bool>,
) -> Result<PreloadOutcome, String> {
    let win = app.get_window("main").ok_or("Main window not found")?;
    let automatic = explicit_reload != Some(true);
    if automatic {
        if let Some(outcome) = automatic_preload_blocked(&state, &win, &request.service_id) {
            return Ok(outcome);
        }
    }
    let service_id = &request.service_id;
    let creation = state.creations.begin(service_id);
    let _turn = creation.wait_turn().await;
    if !creation.is_current() || state.created.lock().unwrap().contains(service_id) {
        return Ok(PreloadOutcome::Complete);
    }
    let sw = *state.sidebar_w.lock().unwrap();
    let (_, size) = service_rect(&win, sw)?;
    create_requested_webview(&state, &win, &request, &creation, automatic, size).await
}

async fn create_requested_webview(
    state: &State<'_, AppState>,
    win: &tauri::Window,
    request: &ServiceViewRequest,
    creation: &Creation,
    automatic: bool,
    size: LogicalSize<f64>,
) -> Result<PreloadOutcome, String> {
    let offscreen = LogicalPosition::new(-30000.0, 0.0);
    let app_data = win
        .app_handle()
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?;
    let sandbox_id = sandbox_for_service(&state.settings.lock().unwrap(), &request.service_id);
    create_service_webview(
        state,
        win,
        &app_data,
        &request.service_id,
        &request.recipe_id,
        request.custom_url.as_deref(),
        request.team.as_deref(),
        request.user_agent_pref.as_deref(),
        request.open_links_externally,
        sandbox_id.as_deref(),
        request.dark.clone().and_then(DarkSettings::into_opts),
        offscreen,
        size,
        creation,
        automatic,
    )
    .await
}

pub(crate) fn hide_service_webviews(app: &AppHandle, state: &AppState) {
    *state.desired_active.lock().unwrap() = None;
    let active = state.active.lock().unwrap().clone();
    let hide_inactive = hide_inactive_on_windows(state);
    let created: Vec<String> = if hide_inactive {
        active.iter().cloned().collect()
    } else {
        state.created.lock().unwrap().iter().cloned().collect()
    };
    for sid in created {
        if let Some(wv) = app.get_webview(&format!("svc-{sid}")) {
            // Hide the selected child so the shell regains input for full-screen panels.
            let hidden = hide_inactive || active.as_deref() == Some(sid.as_str());
            #[cfg(windows)]
            let hidden = hidden || super::suspension::windows::hide_inactive(state, &sid);
            park_service(&wv, hidden, None);
        }
    }
    *state.active.lock().unwrap() = None;
    #[cfg(windows)]
    super::suspension::windows::refresh(app);
    // A hidden child webview can retain keyboard focus on Windows. Explicitly focus the
    // shell webview so Esc and shortcut toggles immediately work in quick switchers and
    // every other full-screen Tauridium panel opened from a focused service.
    if let Some(shell) = app.get_webview("main") {
        let _ = shell.set_focus();
    }
}

#[tauri::command]
pub(crate) fn hide_all_services(app: AppHandle, state: State<'_, AppState>) {
    hide_service_webviews(&app, &state);
}

#[tauri::command]
pub(crate) fn close_service(
    app: AppHandle,
    state: State<'_, AppState>,
    service_id: String,
    only_if_inactive: Option<bool>,
) -> bool {
    // Windows inactive views are unloaded only by the activity-aware monitor.
    if cfg!(windows) && only_if_inactive == Some(true) {
        return false;
    }
    if only_if_inactive == Some(true)
        && (state.desired_active.lock().unwrap().as_deref() == Some(service_id.as_str())
            || state.active.lock().unwrap().as_deref() == Some(service_id.as_str())
            || !state.created.lock().unwrap().contains(&service_id))
    {
        return false;
    }
    close_service_ids(&app, &state, std::slice::from_ref(&service_id));
    true
}

#[cfg(windows)]
pub(super) fn hibernate_monitored_view(app: &AppHandle, id: &str) -> bool {
    let state = app.state::<AppState>();
    let creation = state.creations.begin(id);
    let Some(_turn) = creation.try_turn() else {
        return false;
    };
    if state.desired_active.lock().unwrap().as_deref() == Some(id)
        || state.active.lock().unwrap().as_deref() == Some(id)
        || !state.created.lock().unwrap().contains(id)
    {
        return false;
    }
    let Some(webview) = app.get_webview(&format!("svc-{id}")) else {
        return false;
    };
    if let Err(error) = webview.close() {
        eprintln!("Unable to unload an inactive WebView2: {error}");
        return false;
    }
    // A concurrent selection waits on this same slot and can recreate the view
    // using the original storage and URL. Leave its creation token valid.
    state.badges.remove([id]);
    state.hibernated.lock().unwrap().insert(id.to_owned());
    state.created.lock().unwrap().remove(id);
    state.download_workspaces.lock().unwrap().remove(id);
    true
}

#[tauri::command]
pub(crate) fn set_sidebar_width(app: AppHandle, state: State<'_, AppState>, width: f64) {
    *state.sidebar_w.lock().unwrap() = width.clamp(MIN_RUNTIME_SIDEBAR_W, MAX_SIDEBAR_W);
    reposition_active(&app);
}

#[tauri::command]
pub(crate) fn close_services(app: AppHandle, state: State<'_, AppState>) {
    state.creations.cancel_all();
    *state.desired_active.lock().unwrap() = None;
    let created: Vec<String> = state.created.lock().unwrap().drain().collect();
    #[cfg(windows)]
    state.hibernated.lock().unwrap().clear();
    state.badges.remove(&created);
    for sid in created {
        let label = format!("svc-{sid}");
        #[cfg(windows)]
        super::suspension::windows::detach(&app, label.clone());
        if let Some(wv) = app.get_webview(&label) {
            let _ = wv.close();
        }
    }
    *state.active.lock().unwrap() = None;
    state.download_workspaces.lock().unwrap().clear();
}

pub(super) fn close_service_ids(app: &AppHandle, state: &AppState, service_ids: &[String]) {
    let ids: HashSet<&str> = service_ids.iter().map(String::as_str).collect();
    state.creations.cancel(service_ids);
    state.badges.remove(service_ids);
    for service_id in service_ids {
        let label = format!("svc-{service_id}");
        #[cfg(windows)]
        super::suspension::windows::detach(app, label.clone());
        if let Some(wv) = app.get_webview(&label) {
            let _ = wv.close();
        }
        #[cfg(windows)]
        state.hibernated.lock().unwrap().remove(service_id);
        state.created.lock().unwrap().remove(service_id);
        state.download_workspaces.lock().unwrap().remove(service_id);
    }
    if state
        .active
        .lock()
        .unwrap()
        .as_deref()
        .is_some_and(|active| ids.contains(active))
    {
        *state.active.lock().unwrap() = None;
    }
    if state
        .desired_active
        .lock()
        .unwrap()
        .as_deref()
        .is_some_and(|active| ids.contains(active))
    {
        *state.desired_active.lock().unwrap() = None;
    }
}

#[tauri::command]
pub(crate) async fn set_service_suspension(
    app: AppHandle,
    state: State<'_, AppState>,
    request: ServiceViewRequest,
    idle_seconds: Option<u32>,
) -> Result<serde_json::Value, String> {
    use super::suspension::{Preference, SETTINGS_KEY};
    use crate::app_settings::validation::merge_app_settings_value;
    if !cfg!(windows) {
        return Err("Service suspension requires Windows and WebView2".into());
    }
    let id = request.service_id;
    crate::require_known_service(&state, &id)?;
    let preference = if let Some(idle_seconds) = idle_seconds {
        if sandbox_for_service(&state.settings.lock().unwrap(), &id).is_some() {
            return Err("WebView2 suspension requires an isolated service session".into());
        }
        let flags = state
            .flags
            .lock()
            .unwrap()
            .get(&id)
            .copied()
            .unwrap_or_default();
        let requires_background = flags.notif || flags.badge;
        #[cfg(windows)]
        let requires_background = requires_background || flags.background_required;
        if requires_background {
            return Err("Turn off notifications, badges, and wake-on-activity for this service before opting in".into());
        }
        let data = app
            .path()
            .app_data_dir()
            .map_err(|error| error.to_string())?;
        let config = super::navigation::recipe_config(&app, &data, &request.recipe_id).await?;
        let templates = super::navigation::service_custom_url_template_values(
            &state.settings.lock().unwrap(),
            &id,
        );
        let url = super::navigation::resolve_url(
            &config,
            request.custom_url.as_deref(),
            request.team.as_deref(),
            &templates,
        )?;
        let url =
            tauri::Url::parse(&url).map_err(|_| "Unable to determine the service's web origin")?;
        let preference = Preference {
            recipe_id: request.recipe_id,
            origin: url.origin().ascii_serialization(),
            idle_seconds,
        };
        preference.validate()?;
        Some(preference)
    } else {
        None
    };
    let _write = state.settings_write.lock().unwrap();
    crate::require_known_service(&state, &id)?;
    let mut settings = crate::app_settings::read_app_settings_value(&app);
    let policies = settings
        .get_mut(SETTINGS_KEY)
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("Service suspension settings are unavailable")?;
    if let Some(preference) = preference {
        policies.insert(
            id,
            serde_json::to_value(preference).map_err(|error| error.to_string())?,
        );
    } else {
        policies.remove(&id);
    }
    let settings = merge_app_settings_value(&settings)?;
    crate::app_settings::persist_app_settings(&app, &state, &settings)?;
    Ok(settings)
}
