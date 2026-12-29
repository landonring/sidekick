mod agent;
mod ax;
mod bridge;
mod capture;
mod cloud;
mod engine;
mod holdkey;
mod input;
mod model;
mod risk;
mod skills;
mod tts;
mod updater;

use base64::Engine as _;
use model::*;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use tokio::sync::Notify;

// Floating Sidekick icon geometry (window label "bar"). Idle shows only the
// icon; when a status pill is visible the window widens around the icon.
const BAR_IDLE_W: f64 = 76.0;
const BAR_IDLE_H: f64 = 80.0;
const BAR_FULL_W: f64 = 200.0;
const BAR_FULL_H: f64 = 164.0;
static BAR_EXPANDED: AtomicBool = AtomicBool::new(false);

fn bar_rect(pos_x: f64, pos_y: f64, from_expanded: bool, to_expanded: bool) -> (f64, f64, f64, f64) {
    let dx = (BAR_FULL_W - BAR_IDLE_W) / 2.0;
    let x = match (from_expanded, to_expanded) {
        (false, true) => pos_x - dx,
        (true, false) => pos_x + dx,
        _ => pos_x,
    };
    let (w, h) = if to_expanded {
        (BAR_FULL_W, BAR_FULL_H)
    } else {
        (BAR_IDLE_W, BAR_IDLE_H)
    };
    (x, pos_y, w, h)
}

fn bar_logical_pos(win: &tauri::WebviewWindow) -> Option<(f64, f64)> {
    let pos = win.outer_position().ok()?;
    let sf = win.scale_factor().unwrap_or(1.0);
    Some((pos.x as f64 / sf, pos.y as f64 / sf))
}

fn clamp_to_monitor(win: &tauri::WebviewWindow, x: f64, y: f64, w: f64, h: f64) -> (f64, f64) {
    let mon = win
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| win.primary_monitor().ok().flatten());
    if let Some(mon) = mon {
        let ms = mon.scale_factor();
        let mx = mon.position().x as f64 / ms;
        let my = mon.position().y as f64 / ms;
        let mw = mon.size().width as f64 / ms;
        let mh = mon.size().height as f64 / ms;
        return (
            x.clamp(mx, (mx + mw - w).max(mx)),
            y.clamp(my, (my + mh - h).max(my)),
        );
    }
    (x, y)
}

/// Grow or shrink the icon window around the icon so little empty space blocks
/// clicks on the apps below.
fn bar_set_expanded(app: &AppHandle, expanded: bool) {
    let Some(win) = app.get_webview_window("bar") else {
        return;
    };
    let prev = BAR_EXPANDED.swap(expanded, Ordering::SeqCst);
    if prev == expanded {
        return;
    }
    if let Some((x, y)) = bar_logical_pos(&win) {
        let (nx, ny, w, h) = bar_rect(x, y, prev, expanded);
        let (nx, ny) = clamp_to_monitor(&win, nx, ny, w, h);
        let _ = win.set_size(tauri::LogicalSize::new(w, h));
        let _ = win.set_position(tauri::LogicalPosition::new(nx, ny));
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_state(shared: State<Shared>) -> Value {
    shared.snapshot()
}

#[tauri::command]
fn set_settings(app: AppHandle, shared: State<Shared>, patch: Value) -> Value {
    let (prev, next) = {
        let cur = shared.settings.lock().unwrap().clone();
        let n = apply_settings_patch(&cur, &patch);
        *shared.settings.lock().unwrap() = n.clone();
        save_settings(&shared.settings_path, &n);
        (cur, n)
    };
    tts::on_settings_changed(&app, &prev, &next);
    if let Some(win) = app.get_webview_window("bar") {
        let _ = win.set_always_on_top(next.always_on_top);
    }
    emit_state(&app, &shared);
    shared.snapshot()
}

#[tauri::command]
async fn start_task(
    app: AppHandle,
    shared: State<'_, Shared>,
    goal: String,
    mode: String,
) -> Result<Value, String> {
    let goal = goal.trim().to_string();
    if goal.is_empty() {
        return Err("Type what you want Sidekick to do.".into());
    }
    if shared.status() != Status::Idle {
        return Err("A task is already running. Stop it first.".into());
    }
    if !capture::accessibility_trusted() {
        return Err(
            "Accessibility permission is needed so Sidekick can click and type. Open Settings > Permissions in Sidekick."
                .into(),
        );
    }
    if !capture::screen_recording_allowed() {
        return Err(
            "Screen Recording permission is needed so Sidekick can see the screen. Open Settings > Permissions in Sidekick."
                .into(),
        );
    }
    let teach = mode == "teach";
    shared.teach_mode.store(teach, Ordering::Relaxed);
    let task_id = uuid::Uuid::new_v4().to_string();
    let ctl = TaskHandle {
        stop: Arc::new(AtomicBool::new(false)),
        pause: Arc::new(AtomicBool::new(false)),
        notify: Arc::new(Notify::new()),
    };
    {
        let _guard = shared.task_event_lock.lock().unwrap();
        *shared.task.lock().unwrap() = Some(ctl.clone());
        *shared.current_task.lock().unwrap() = Some(task_id.clone());
    }
    shared.set_status(Status::Running, "Starting");
    emit_state(&app, &shared);

    let tid = task_id.clone();
    let app2 = app.clone();
    tauri::async_runtime::spawn(async move {
        agent::run_task(app2, goal, mode, tid, ctl).await;
    });
    Ok(json!({"task_id": task_id}))
}

/// Stop the current task and detach it from the UI right away. The old agent
/// loop checks for cancellation (including in-flight engine requests) and stops
/// without emitting any more events, so a new task cannot mix with it.
fn cancel_active_task(app: &AppHandle, summary: &str) {
    let shared = app.state::<Shared>();
    let _guard = shared.task_event_lock.lock().unwrap();
    if let Some(h) = shared.task.lock().unwrap().take() {
        h.stop.store(true, Ordering::Relaxed);
        h.notify.notify_waiters();
    }
    let task_id = shared.current_task.lock().unwrap().take();
    shared.confirms.lock().unwrap().clear();
    shared.answers.lock().unwrap().clear();
    *shared.active_step.lock().unwrap() = None;
    tts::stop_speaking(app);
    clear_annotations(app);
    if let Some(task_id) = task_id {
        emit_task(
            app,
            json!({"type": "done", "task_id": task_id, "ok": false, "summary": summary}),
        );
    }
    if shared.status() != Status::Idle {
        shared.set_status(Status::Idle, "");
        emit_state(app, &shared);
    }
}

#[tauri::command]
fn stop_task(app: AppHandle) -> Value {
    cancel_active_task(&app, "Stopped.");
    json!({"ok": true})
}

#[tauri::command]
fn pause_task(app: AppHandle, shared: State<Shared>) -> Value {
    let _guard = shared.task_event_lock.lock().unwrap();
    if let Some(h) = shared.task.lock().unwrap().as_ref() {
        if shared.current_task.lock().unwrap().is_some() {
            h.pause.store(true, Ordering::Relaxed);
            shared.set_status(Status::Paused, "Paused");
            emit_state(&app, &shared);
            emit_task(&app, json!({"type": "status", "status": "paused", "message": "Paused"}));
        }
    }
    json!({"ok": true})
}

#[tauri::command]
fn resume_task(app: AppHandle, shared: State<Shared>) -> Value {
    let _guard = shared.task_event_lock.lock().unwrap();
    if let Some(h) = shared.task.lock().unwrap().as_ref() {
        if shared.current_task.lock().unwrap().is_some() {
            h.pause.store(false, Ordering::Relaxed);
            shared.set_status(Status::Running, "Resumed");
            emit_state(&app, &shared);
            emit_task(&app, json!({"type": "status", "status": "running", "message": "Resumed"}));
        }
    }
    json!({"ok": true})
}

#[tauri::command]
fn confirm_action(shared: State<Shared>, id: String, approved: bool) -> Value {
    let sender = shared.confirms.lock().unwrap().remove(&id);
    if let Some(tx) = sender {
        let _ = tx.send(approved);
        json!({"ok": true})
    } else {
        json!({"ok": false})
    }
}

#[tauri::command]
fn answer_question(shared: State<Shared>, id: String, answer: String) -> Value {
    let sender = shared.answers.lock().unwrap().remove(&id);
    if let Some(tx) = sender {
        let _ = tx.send(answer);
        json!({"ok": true})
    } else {
        json!({"ok": false})
    }
}

#[tauri::command]
fn set_teach_mode(app: AppHandle, shared: State<Shared>, enabled: bool) -> Value {
    shared.teach_mode.store(enabled, Ordering::Relaxed);
    emit_state(&app, &shared);
    json!({"ok": true})
}

#[tauri::command]
fn check_permissions(app: AppHandle, shared: State<Shared>) -> Permissions {
    let _ = &app;
    let perms = capture::check_permissions();
    *shared.permissions.lock().unwrap() = perms.clone();
    if capture::screen_recording_allowed() == false {
        // Do not auto-prompt on every poll; the frontend opens the settings pane.
    }
    perms
}

/// Ask macOS for a permission natively. This adds Sidekick to the System
/// Settings list when it is missing. For the microphone it never waits more
/// than 700 ms, so opening the Settings pane is not held up by the prompt.
async fn prompt_permission(kind: &str) {
    match kind {
        "screen" => {
            let _ = capture::request_screen_recording();
        }
        "accessibility" => {
            let _ = capture::accessibility_prompt();
        }
        "microphone" => {
            let _ = tokio::time::timeout(Duration::from_millis(700), capture::request_microphone()).await;
        }
        _ => {}
    }
}

#[tauri::command]
async fn open_permission_settings(kind: String) -> Result<Value, String> {
    prompt_permission(&kind).await;
    capture::open_permission_settings(&kind)?;
    Ok(json!({"ok": true}))
}

#[tauri::command]
async fn request_microphone(app: AppHandle) -> Value {
    // Hold-to-talk must not record Sidekick's own spoken reply.
    tts::stop_speaking(&app);
    let ok = capture::request_microphone().await;
    json!({"ok": ok, "status": capture::mic_status()})
}

/// Fix a stale macOS permission entry: reset only Sidekick's own entry, ask
/// macOS again (which re-adds Sidekick to the list), and open the right pane.
#[tauri::command]
async fn repair_permission(kind: String) -> Result<Value, String> {
    if !["accessibility", "screen", "microphone"].contains(&kind.as_str()) {
        return Err("Unknown permission kind.".into());
    }
    let reset = capture::reset_permission(&kind);
    prompt_permission(&kind).await;
    capture::open_permission_settings(&kind)?;
    Ok(json!({"ok": true, "reset": reset}))
}

/// Bring the chat panel to the front.
fn show_main_panel(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(cls) = objc2::runtime::AnyClass::get(c"NSApplication") {
            unsafe {
                let ns_app: *mut objc2::runtime::AnyObject = objc2::msg_send![cls, sharedApplication];
                let _: () = objc2::msg_send![ns_app, activateIgnoringOtherApps: true];
            }
        }
    }
}

/// The floating icon calls this on a short tap; the Dock icon calls it too.
#[tauri::command]
fn show_main(app: AppHandle) -> Value {
    show_main_panel(&app);
    json!({"ok": true})
}

// --- Floating icon layout and drag (JS asks; Rust moves the window) ----------

#[tauri::command]
fn bar_set_pill(app: AppHandle, shared: State<Shared>, expanded: bool) -> Value {
    let hide_icon = shared.settings.lock().map(|s| s.hide_icon).unwrap_or(false);
    if hide_icon && !expanded {
        // Hide first, then shrink, so the idle icon never flashes into view.
        if let Some(win) = app.get_webview_window("bar") {
            let _ = win.hide();
        }
        bar_set_expanded(&app, false);
    } else {
        bar_set_expanded(&app, expanded);
        if let Some(win) = app.get_webview_window("bar") {
            let _ = win.show();
        }
    }
    json!({"ok": true})
}

#[tauri::command]
fn bar_drag_begin(app: AppHandle) -> Value {
    if let Some(win) = app.get_webview_window("bar") {
        if let Some((x, y)) = bar_logical_pos(&win) {
            return json!({"x": x, "y": y});
        }
    }
    json!({"x": 0.0, "y": 0.0})
}

#[tauri::command]
fn bar_drag_to(app: AppHandle, x: f64, y: f64) -> Value {
    if let Some(win) = app.get_webview_window("bar") {
        let expanded = BAR_EXPANDED.load(Ordering::SeqCst);
        let w = if expanded { BAR_FULL_W } else { BAR_IDLE_W };
        let h = if expanded { BAR_FULL_H } else { BAR_IDLE_H };
        let (nx, ny) = clamp_to_monitor(&win, x, y, w, h);
        let _ = win.set_position(tauri::LogicalPosition::new(nx, ny));
    }
    json!({"ok": true})
}

#[tauri::command]
fn bar_drag_end(app: AppHandle) -> Value {
    let Some(win) = app.get_webview_window("bar") else {
        return json!({"ok": true});
    };
    if let Some((x, y)) = bar_logical_pos(&win) {
        // Save the idle-window top-left: that is the icon's resting place.
        let dx = (BAR_FULL_W - BAR_IDLE_W) / 2.0;
        let icon_x = if BAR_EXPANDED.load(Ordering::SeqCst) { x + dx } else { x };
        let shared = app.state::<Shared>();
        let mut s = shared.settings.lock().unwrap();
        s.bar_x = Some(icon_x);
        s.bar_y = Some(y);
        save_settings(&shared.settings_path, &s);
    }
    json!({"ok": true})
}

#[tauri::command]
async fn capture_screen() -> Result<Value, String> {
    let shot = tauri::async_runtime::spawn_blocking(capture::capture_screen)
        .await
        .map_err(|e| e.to_string())??;
    Ok(json!({
        "image_b64": shot.b64,
        "width": shot.width,
        "height": shot.height,
        "screen_w": shot.geom.points_w,
        "screen_h": shot.geom.points_h,
    }))
}

#[tauri::command]
async fn engine_ensure(app: AppHandle) -> Value {
    engine::ensure_started(&app).await;
    let shared = app.state::<Shared>();
    let e = shared.engine.lock().unwrap().clone();
    json!({"ok": e.ready, "error": e.error})
}

#[tauri::command]
async fn engine_health(app: AppHandle) -> Result<Value, String> {
    let shared = app.state::<Shared>();
    engine_request_health(shared.inner()).await
}

async fn engine_request_health(shared: &Shared) -> Result<Value, String> {
    engine::engine_request(shared, reqwest::Method::GET, "/health", None).await
}

#[tauri::command]
async fn models_get(app: AppHandle) -> Result<Value, String> {
    let shared = app.state::<Shared>();
    engine::engine_request(shared.inner(), reqwest::Method::GET, "/models", None).await
}

#[tauri::command]
async fn models_pull(app: AppHandle, id: String) -> Result<Value, String> {
    let shared = app.state::<Shared>();
    engine::engine_request(
        shared.inner(),
        reqwest::Method::POST,
        "/models/pull",
        Some(json!({"id": id})),
    )
    .await
}

#[tauri::command]
async fn models_set_active(app: AppHandle, patch: Value) -> Result<Value, String> {
    let shared = app.state::<Shared>();
    engine::engine_request(
        shared.inner(),
        reqwest::Method::POST,
        "/models/active",
        Some(patch),
    )
    .await
}

#[tauri::command]
async fn stt_transcribe(
    app: AppHandle,
    audio_b64: String,
    mime: String,
    final_: bool,
) -> Result<Value, String> {
    let shared = app.state::<Shared>();
    let audio = base64::engine::general_purpose::STANDARD
        .decode(audio_b64.trim())
        .map_err(|e| format!("Bad audio data: {e}"))?;
    if audio.is_empty() {
        return Ok(json!({"text": "", "final": final_}));
    }
    engine::engine_stt(shared.inner(), audio, &mime, final_).await
}

#[tauri::command]
async fn stt_status(app: AppHandle) -> Result<Value, String> {
    let shared = app.state::<Shared>();
    engine::engine_request(shared.inner(), reqwest::Method::GET, "/stt/status", None).await
}

#[tauri::command]
async fn tts_status(app: AppHandle) -> Result<Value, String> {
    let shared = app.state::<Shared>();
    engine::engine_request(shared.inner(), reqwest::Method::GET, "/tts/status", None).await
}

#[tauri::command]
async fn tts_voices(app: AppHandle) -> Result<Value, String> {
    let shared = app.state::<Shared>();
    engine::engine_request(shared.inner(), reqwest::Method::GET, "/tts/voices", None).await
}

#[tauri::command]
async fn tts_speak(
    app: AppHandle,
    shared: State<'_, Shared>,
    text: String,
    voice: Option<String>,
    speed: Option<f64>,
) -> Result<Value, String> {
    let saved = shared.settings.lock().unwrap().tts_voice.clone();
    let picked = voice
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or(saved);
    if !tts::is_valid_voice(&picked) {
        return Err(format!("Unknown voice: {picked}"));
    }
    tts::speak_now(&app, &text, Some(&picked), speed, false).await
}

#[tauri::command]
async fn check_update(app: AppHandle) -> Value {
    let info = {
        let shared = app.state::<Shared>();
        updater::check(&shared.client).await
    };
    {
        let shared = app.state::<Shared>();
        let mut u = shared.update.lock().unwrap();
        u.available = info.available;
        u.version = info.latest.clone();
        u.url = info.url.clone();
        u.notes = info.notes.clone().unwrap_or_default();
        emit_state(&app, &shared);
    }
    serde_json::to_value(info).unwrap_or_else(|_| json!({}))
}

#[tauri::command]
async fn install_update(app: AppHandle) -> Value {
    let shared = app.state::<Shared>();
    let info = updater::check(&shared.client).await;
    if let Some(err) = &info.error {
        return json!({"ok": false, "message": err});
    }
    if !info.available {
        return json!({"ok": false, "message": "Sidekick is already up to date."});
    }
    match updater::install(&shared.client, &info).await {
        Ok(message) => json!({"ok": true, "message": message}),
        Err(message) => json!({"ok": false, "message": message}),
    }
}

#[tauri::command]
fn open_url(url: String) -> Result<Value, String> {
    let ok = url.starts_with("http://")
        || url.starts_with("https://")
        || url.starts_with("x-apple.systempreferences:");
    if !ok {
        return Err("Only web links can be opened.".into());
    }
    std::process::Command::new("open")
        .arg(&url)
        .status()
        .map_err(|e| e.to_string())?;
    Ok(json!({"ok": true}))
}

// ---------------------------------------------------------------------------
// Background monitor (engine health, extension connection, permissions)
// ---------------------------------------------------------------------------

async fn monitor_loop(app: AppHandle) {
    let mut last_ext = false;
    let mut last_perm = Permissions {
        accessibility: !true,
        screen: !true,
        microphone: !true,
    };
    let mut health_failures = 0u32;
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let ext = {
            let shared = app.state::<Shared>();
            shared.bridge.is_connected()
        };
        let perms = capture::check_permissions();
        let mut changed = ext != last_ext || perms != last_perm;
        last_ext = ext;
        last_perm = perms.clone();

        let shared = app.state::<Shared>();
        {
            let mut p = shared.permissions.lock().unwrap();
            if *p != perms {
                *p = perms;
            }
        }
        let (running, backend_now) = {
            let e = shared.engine.lock().unwrap();
            (e.running, e.backend.clone())
        };
        if running && backend_now != "starting" {
            match engine::fetch_health(shared.inner()).await {
                Ok(h) => {
                    health_failures = 0;
                    let backend = h
                        .pointer("/backend/name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("none")
                        .to_string();
                    let backend_ready = h
                        .pointer("/backend/ready")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let backend_err = h
                        .pointer("/backend/error")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    let mut e = shared.engine.lock().unwrap();
                    if e.backend != backend
                        || e.ready != backend_ready
                        || e.error != backend_err
                    {
                        e.backend = backend;
                        e.ready = backend_ready;
                        e.error = backend_err;
                        changed = true;
                    }
                }
                Err(_) => {
                    // Mark the engine down after two misses so "Start engine"
                    // (and engine_ensure) can start a fresh one.
                    health_failures += 1;
                    if health_failures >= 2 {
                        let mut e = shared.engine.lock().unwrap();
                        if e.running && e.backend != "starting" {
                            e.running = false;
                            e.ready = false;
                            e.pid = None;
                            e.error = Some(
                                "The engine stopped. Press Start engine or open Sidekick again."
                                    .into(),
                            );
                            changed = true;
                        }
                    }
                }
            }
        } else {
            health_failures = 0;
        }
        if changed {
            emit_state(&app, &shared);
        }
    }
}

fn emergency_stop(app: &AppHandle) {
    cancel_active_task(app, "Stopped by shortcut.");
    emit_task(
        app,
        json!({"type": "status", "status": "idle", "message": "Stopped by shortcut"}),
    );
}

// ---------------------------------------------------------------------------
// App entry
// ---------------------------------------------------------------------------

pub fn run() {
    let token = uuid::Uuid::new_v4().to_string();
    let support = engine::app_support_dir();
    let _ = std::fs::create_dir_all(&support);
    // Kill an engine orphaned by an earlier launch (force quit, crash, old build)
    // before any window can call it with the new launch's token.
    engine::cleanup_stale_engine(&support);
    let settings_path = support.join("settings.json");
    let mut settings = load_settings(&settings_path);
    // One-time migration: move an old plain-file cloud key into the Keychain and
    // remove old cloud keys from engine-settings.json.
    cloud::migrate_legacy(&mut settings, &settings_path, &support);
    // On Intel Macs the 8B vision model takes minutes per screenshot. Move an
    // old 8B setting to the fast 4B instruct model once.
    #[cfg(target_arch = "x86_64")]
    if settings.model_mode == "local" && settings.active_local == "qwen3-vl-8b" {
        settings.active_local = "qwen3-vl-4b".to_string();
        save_settings(&settings_path, &settings);
    }
    let shared = Shared::new(support, token, settings);

    let toggle_sc = Shortcut::new(Some(Modifiers::SUPER | Modifiers::SHIFT), Code::Space);
    let stop_sc = Shortcut::new(Some(Modifiers::SUPER | Modifiers::SHIFT), Code::Escape);

    let app = tauri::Builder::default()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    if event.state() != ShortcutState::Pressed {
                        return;
                    }
                    if shortcut == &stop_sc {
                        emergency_stop(app);
                        let _ = app.emit("hotkey", json!({"name": "stop"}));
                    } else if shortcut == &toggle_sc {
                        let _ = app.emit("hotkey", json!({"name": "talk"}));
                    }
                })
                .build(),
        )
        .manage(shared)
        .invoke_handler(tauri::generate_handler![
            get_state,
            set_settings,
            start_task,
            stop_task,
            pause_task,
            resume_task,
            confirm_action,
            answer_question,
            set_teach_mode,
            check_permissions,
            open_permission_settings,
            request_microphone,
            repair_permission,
            show_main,
            bar_set_pill,
            bar_drag_begin,
            bar_drag_to,
            bar_drag_end,
            capture_screen,
            engine_ensure,
            engine_health,
            models_get,
            models_pull,
            models_set_active,
            stt_transcribe,
            stt_status,
            tts_status,
            tts_voices,
            tts_speak,
            check_update,
            install_update,
            open_url,
            cloud::cloud_providers,
            cloud::cloud_keys_add,
            cloud::cloud_keys_update,
            cloud::cloud_keys_remove,
            cloud::cloud_keys_reorder,
            cloud::cloud_keys_test,
            cloud::cloud_models_fetch,
            cloud::cloud_custom_set,
            cloud::select_model
        ])
        .setup(move |app| {
            // --- Overlay: full main display, transparent, click-through.
            if let Some(overlay) = app.get_webview_window("overlay") {
                let _ = overlay.set_ignore_cursor_events(true);
                let _ = overlay.set_always_on_top(true);
                let _ = overlay.set_visible_on_all_workspaces(true);
                if let Ok(Some(mon)) = overlay.primary_monitor() {
                    let scale = mon.scale_factor();
                    let lw = mon.size().width as f64 / scale;
                    let lh = mon.size().height as f64 / scale;
                    let _ = overlay.set_position(tauri::LogicalPosition::new(0.0, 0.0));
                    let _ = overlay.set_size(tauri::LogicalSize::new(lw, lh));
                }
            }

            // --- Dock icon (window "bar"): small floating app icon. Starts at its
            // saved place, or top center. Drag to move, hold to talk, tap for the panel.
            if let Some(bar) = app.get_webview_window("bar") {
      // Never steal keyboard focus from the user's app or the main panel.
      let _ = bar.set_focusable(false);
      let _ = bar.set_always_on_top(true);
                let _ = bar.set_visible_on_all_workspaces(true);
                let (saved_x, saved_y, hide_icon) = {
                    let shared = app.state::<Shared>();
                    let s = shared.settings.lock().unwrap();
                    (s.bar_x, s.bar_y, s.hide_icon)
                };
                if let Ok(Some(mon)) = bar.primary_monitor() {
                    let scale = mon.scale_factor();
                    let mx = mon.position().x as f64 / scale;
                    let my = mon.position().y as f64 / scale;
                    let lw = mon.size().width as f64 / scale;
                    let lh = mon.size().height as f64 / scale;
                    let (bx, by) = match (saved_x, saved_y) {
                        (Some(x), Some(y)) => (x, y),
                        _ => (mx + (lw - BAR_IDLE_W) / 2.0, my + 14.0),
                    };
                    let nx = bx.clamp(mx, (mx + lw - BAR_IDLE_W).max(mx));
                    let ny = by.clamp(my, (my + lh - BAR_IDLE_H).max(my));
                    let _ = bar.set_position(tauri::LogicalPosition::new(nx, ny));
                }
                if hide_icon {
                    let _ = bar.hide();
                }
            }

            // --- Main panel: closing the window hides it. The dock icon (or an
            // update check) can bring it back; Cmd+Q still quits the app.
            if let Some(main) = app.get_webview_window("main") {
                let main_win = main.clone();
                main.on_window_event(move |event| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = main_win.hide();
                    }
                });
            }

            // --- Global shortcuts.
            let gs = app.global_shortcut();
            let _ = gs.register(toggle_sc);
            let _ = gs.register(stop_sc);

            // --- Initial permissions snapshot.
            {
                let shared = app.state::<Shared>();
                *shared.permissions.lock().unwrap() = capture::check_permissions();
            }

            // --- Extension bridge server.
            let bridge = app.state::<Shared>().bridge.clone();
            tauri::async_runtime::spawn(async move {
                bridge::serve(bridge).await;
            });

            // --- Engine sidecar.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                engine::start_engine(handle).await;
            });

            // --- Monitor loop.
            let handle2 = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                monitor_loop(handle2).await;
            });

            // --- Hold-to-talk key (default: Command; changeable in Settings).
            let handle_hk = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                holdkey::monitor(handle_hk).await;
            });

            // --- Emit initial state once the windows are up.
            let handle3 = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_millis(600)).await;
                let shared = handle3.state::<Shared>();
                emit_state(&handle3, &shared);
                let _ = handle3.emit("hotkey", json!({"name": "ready"}));
            });

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Sidekick");
    app.run(|app_handle, event| {
        match event {
            // Stop the Python engine on quit. Without this it stays on port 47821
            // with an old token, and the next launch gets 401 Unauthorized.
            tauri::RunEvent::Exit => engine::shutdown_engine(app_handle),
            // Clicking Sidekick in the Dock brings back the main panel, even when
            // the floating icon is hidden.
            tauri::RunEvent::Reopen { .. } => show_main_panel(app_handle),
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_rect_expands_around_the_icon() {
        let (idle_x, idle_y) = (300.0, 20.0);
        let (ex, ey, ew, eh) = bar_rect(idle_x, idle_y, false, true);
        assert_eq!((ew, eh), (BAR_FULL_W, BAR_FULL_H));
        assert_eq!(ey, idle_y);
        // The icon stays at the same screen point when the window widens.
        let icon_center_idle = idle_x + BAR_IDLE_W / 2.0;
        let icon_center_expanded = ex + BAR_FULL_W / 2.0;
        assert!((icon_center_idle - icon_center_expanded).abs() < 1e-9);
        let (cx, cy, cw, ch) = bar_rect(ex, ey, true, false);
        assert_eq!((cx, cy, cw, ch), (idle_x, idle_y, BAR_IDLE_W, BAR_IDLE_H));
        // Same state is a no-op.
        let (sx, sy, sw, sh) = bar_rect(ex, ey, true, true);
        assert_eq!((sx, sy, sw, sh), (ex, ey, BAR_FULL_W, BAR_FULL_H));
    }
}
