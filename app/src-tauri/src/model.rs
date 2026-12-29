use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{oneshot, Notify};

use crate::bridge::Bridge;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const ENGINE_PORT: u16 = 47821;
pub const BRIDGE_PORT: u16 = 47820;

/// Metadata for one saved cloud key. The secret itself lives only in the macOS
/// Keychain (service `app.sidekick.desktop.cloudkeys`, account = `id`).
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct CloudKeyMeta {
    pub id: String,
    pub provider: String,
    pub name: String,
    pub last4: String,
    pub enabled: bool,
    /// Unix seconds as a string.
    pub created_at: String,
}

impl Default for CloudKeyMeta {
    fn default() -> Self {
        Self {
            id: String::new(),
            provider: String::new(),
            name: String::new(),
            last4: String::new(),
            enabled: true,
            created_at: String::new(),
        }
    }
}

/// Result of the last live key test for a provider (no secret inside).
#[derive(Clone, Serialize, Deserialize, Debug, Default, PartialEq)]
#[serde(default)]
pub struct CloudTestResult {
    pub ok: bool,
    pub vision: bool,
    pub kind: String,
    pub latency_ms: u64,
    pub message: String,
}

#[derive(Clone, Serialize, Deserialize, Debug, Default, PartialEq)]
#[serde(default)]
pub struct CustomCloud {
    pub base_url: String,
    pub model: String,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub always_on_top: bool,
    /// "risky" | "all" | "never"
    pub confirm_mode: String,
    pub blocklist: Vec<String>,
    pub panel_width: f64,
    pub voice_enabled: bool,
    pub max_steps: u32,
    pub fast_mode: bool,
    /// "local" | "cloud"
    pub model_mode: String,
    /// Local vision model id (e.g. "qwen3-vl-8b").
    pub active_local: String,
    /// Provider id when a cloud model is chosen.
    pub active_provider: String,
    pub active_cloud_model: String,
    /// True after the user accepts the cloud data-sharing notice.
    pub cloud_ack: bool,
    pub cloud_keys: Vec<CloudKeyMeta>,
    pub cloud_tests: HashMap<String, CloudTestResult>,
    pub custom_cloud: CustomCloud,
    /// True after the user finishes the first-run setup slides.
    pub setup_done: bool,
    /// Saved top-left of the floating Sidekick icon (idle window) in logical points.
    pub bar_x: Option<f64>,
    pub bar_y: Option<f64>,
    /// Modifier key held to talk: "cmd" | "opt" | "ctrl" | "shift" | "off".
    pub hold_key: String,
    /// Hide the floating icon until a request needs it.
    pub hide_icon: bool,
    /// Kokoro voice used for spoken replies (one of the five built-in voices).
    pub tts_voice: String,
    /// Mute spoken replies. The reply text still shows in the icon and chat.
    pub tts_muted: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            always_on_top: true,
            confirm_mode: "risky".into(),
            blocklist: vec![
                "1Password".into(),
                "Keychain Access".into(),
                "Passwords".into(),
                "Terminal".into(),
                "System Settings".into(),
            ],
            panel_width: 430.0,
            voice_enabled: true,
            max_steps: 25,
            fast_mode: false,
            model_mode: "local".into(),
            active_local: "qwen3-vl-8b".into(),
            active_provider: String::new(),
            active_cloud_model: String::new(),
            cloud_ack: false,
            cloud_keys: Vec::new(),
            cloud_tests: HashMap::new(),
            custom_cloud: CustomCloud::default(),
            setup_done: false,
            bar_x: None,
            bar_y: None,
            hold_key: "cmd".into(),
            hide_icon: false,
            tts_voice: crate::tts::DEFAULT_VOICE.into(),
            tts_muted: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Idle,
    Running,
    Paused,
    WaitingConfirm,
    WaitingAnswer,
    Stopping,
}

#[derive(Clone, Serialize, Deserialize, Debug, Default, PartialEq, Eq)]
pub struct Permissions {
    pub accessibility: bool,
    pub screen: bool,
    pub microphone: bool,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct EngineRuntime {
    pub running: bool,
    pub ready: bool,
    pub backend: String,
    pub error: Option<String>,
    pub pid: Option<u32>,
}

impl Default for EngineRuntime {
    fn default() -> Self {
        Self {
            running: false,
            ready: false,
            backend: "none".into(),
            error: None,
            pid: None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Debug, Default)]
pub struct UpdateBadge {
    pub available: bool,
    pub version: Option<String>,
    pub url: Option<String>,
    pub notes: String,
}

#[derive(Clone, Debug)]
pub struct TaskHandle {
    pub stop: Arc<AtomicBool>,
    pub pause: Arc<AtomicBool>,
    pub notify: Arc<Notify>,
}

pub struct Shared {
    pub settings: Mutex<Settings>,
    pub settings_path: PathBuf,
    pub app_support: PathBuf,
    pub status: Mutex<Status>,
    pub status_msg: Mutex<String>,
    pub teach_mode: AtomicBool,
    pub task: Mutex<Option<TaskHandle>>,
    /// task_id of the running task; old loops never clear a newer task.
    pub current_task: Mutex<Option<String>>,
    /// Serializes task events with cancel so a stopped task cannot emit after its done event.
    pub task_event_lock: Mutex<()>,
    pub confirms: Mutex<HashMap<String, oneshot::Sender<bool>>>,
    pub answers: Mutex<HashMap<String, oneshot::Sender<String>>>,
    pub token: String,
    pub client: reqwest::Client,
    pub engine: Mutex<EngineRuntime>,
    pub bridge: Arc<Bridge>,
    pub update: Mutex<UpdateBadge>,
    pub active_step: Mutex<Option<u32>>,
    pub permissions: Mutex<Permissions>,
}

impl Shared {
    pub fn new(app_support: PathBuf, token: String, settings: Settings) -> Self {
        let settings_path = app_support.join("settings.json");
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(180))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            settings: Mutex::new(settings),
            settings_path,
            app_support,
            status: Mutex::new(Status::Idle),
            status_msg: Mutex::new(String::new()),
            teach_mode: AtomicBool::new(false),
            task: Mutex::new(None),
            current_task: Mutex::new(None),
            task_event_lock: Mutex::new(()),
            confirms: Mutex::new(HashMap::new()),
            answers: Mutex::new(HashMap::new()),
            token,
            client,
            engine: Mutex::new(EngineRuntime::default()),
            bridge: Arc::new(Bridge::new()),
            update: Mutex::new(UpdateBadge::default()),
            active_step: Mutex::new(None),
            permissions: Mutex::new(Permissions::default()),
        }
    }

    pub fn status(&self) -> Status {
        *self.status.lock().unwrap()
    }

    pub fn set_status(&self, next: Status, message: &str) {
        *self.status.lock().unwrap() = next;
        *self.status_msg.lock().unwrap() = message.to_string();
    }

    pub fn snapshot(&self) -> Value {
        let settings = self.settings.lock().unwrap().clone();
        let engine = self.engine.lock().unwrap().clone();
        let update = self.update.lock().unwrap().clone();
        let status = self.status();
        let msg = self.status_msg.lock().unwrap().clone();
        let ext_connected = self.bridge.is_connected();
        json!({
            "version": VERSION,
            "status": status,
            "status_message": msg,
            "teach_mode": self.teach_mode.load(Ordering::Relaxed),
            "engine": {
                "running": engine.running,
                "ready": engine.ready,
                "backend": engine.backend,
                "error": engine.error,
            },
            "permissions": self.permissions.lock().unwrap().clone(),
            "extension": { "connected": ext_connected },
            "settings": settings,
            "update": update,
        })
    }
}

pub fn emit_state(app: &tauri::AppHandle, shared: &Shared) {
    use tauri::Emitter;
    let _ = app.emit("state-changed", shared.snapshot());
}

pub fn emit_task(app: &tauri::AppHandle, payload: Value) {
    use tauri::Emitter;
    // Send the event first so the floating icon already shows the reply text
    // when speech starts; speaking is fire-and-forget and never blocks.
    let tts_payload = payload.clone();
    let _ = app.emit("task-event", payload);
    crate::tts::on_task_event(app, &tts_payload);
}

pub fn emit_annotation(app: &tauri::AppHandle, payload: Value) {
    use tauri::Emitter;
    let _ = app.emit("annotation", payload);
}

pub fn emit_cursor(app: &tauri::AppHandle, payload: Value) {
    use tauri::Emitter;
    let _ = app.emit("cursor", payload);
}

pub fn clear_annotations(app: &tauri::AppHandle) {
    use tauri::Emitter;
    let _ = app.emit("annotation-clear", json!({}));
    let _ = app.emit("cursor-clear", json!({}));
}

pub fn load_settings(path: &std::path::Path) -> Settings {
    let mut settings = match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<Settings>(&text).unwrap_or_default(),
        Err(_) => Settings::default(),
    };
    // A hand-edited or old settings file must never break automatic speech.
    if !crate::tts::is_valid_voice(&settings.tts_voice) {
        settings.tts_voice = crate::tts::DEFAULT_VOICE.into();
    }
    settings
}

pub fn save_settings(path: &std::path::Path, settings: &Settings) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(settings) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

/// Merge a JSON patch (object) into `base`. Objects merge recursively; all other
/// values are replaced.
pub fn merge_json(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(b), Value::Object(p)) => {
            for (k, v) in p {
                match b.get_mut(k) {
                    Some(existing) if existing.is_object() && v.is_object() => {
                        merge_json(existing, v)
                    }
                    _ => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (b, p) => *b = p.clone(),
    }
}

pub fn apply_settings_patch(current: &Settings, patch: &Value) -> Settings {
    let mut base = serde_json::to_value(current).unwrap_or_else(|_| json!({}));
    let clean = sanitize_patch(patch);
    merge_json(&mut base, &clean);
    let mut next: Settings = serde_json::from_value(base).unwrap_or_else(|_| current.clone());
    // Clamp/normalize.
    if !["risky", "all", "never"].contains(&next.confirm_mode.as_str()) {
        next.confirm_mode = "risky".into();
    }
    next.hold_key = crate::holdkey::normalize_hold_key(&next.hold_key);
    if !crate::tts::is_valid_voice(&next.tts_voice) {
        next.tts_voice = crate::tts::DEFAULT_VOICE.into();
    }
    next.max_steps = next.max_steps.clamp(1, 100);
    next.panel_width = next.panel_width.clamp(360.0, 900.0);
    next
}

/// Drop unknown keys so a bad patch never breaks settings deserialization.
/// Cloud, key and model fields are intentionally NOT patchable here; they have
/// dedicated commands (so a key or model can never arrive through this path).
fn sanitize_patch(patch: &Value) -> Value {
    let mut out = serde_json::Map::new();
    if let Value::Object(p) = patch {
        let allowed = [
            "always_on_top",
            "confirm_mode",
            "blocklist",
            "panel_width",
            "voice_enabled",
            "max_steps",
            "fast_mode",
            "setup_done",
            "hold_key",
            "hide_icon",
            "tts_voice",
            "tts_muted",
        ];
        for key in allowed {
            if let Some(v) = p.get(key) {
                out.insert(key.to_string(), v.clone());
            }
        }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_clamps_and_ignores_cloud_fields() {
        let cur = Settings::default();
        let next = apply_settings_patch(
            &cur,
            &json!({"panel_width": 2000, "unknown": 1, "model_mode": "cloud", "cloud_keys": [{"id": "x"}], "active_provider": "gemini"}),
        );
        assert_eq!(next.panel_width, 900.0);
        assert_eq!(next.confirm_mode, "risky");
        // Model/key fields cannot be changed through the generic settings patch.
        assert_eq!(next.model_mode, "local");
        assert!(next.cloud_keys.is_empty());
        assert_eq!(next.active_provider, "");
    }

    #[test]
    fn hold_key_and_hide_icon_patch() {
        let cur = Settings::default();
        assert_eq!(cur.hold_key, "cmd");
        assert!(!cur.hide_icon);
        let next = apply_settings_patch(&cur, &json!({"hold_key": "opt", "hide_icon": true}));
        assert_eq!(next.hold_key, "opt");
        assert!(next.hide_icon);
        let bad = apply_settings_patch(&cur, &json!({"hold_key": "capslock", "hide_icon": false}));
        assert_eq!(bad.hold_key, "cmd");
        assert!(!bad.hide_icon);
    }

    #[test]
    fn tts_voice_and_mute_patch() {
        let cur = Settings::default();
        assert_eq!(cur.tts_voice, "af_bella");
        assert!(!cur.tts_muted);
        let next = apply_settings_patch(
            &cur,
            &json!({"tts_voice": "bm_george", "tts_muted": true}),
        );
        assert_eq!(next.tts_voice, "bm_george");
        assert!(next.tts_muted);
        // Unknown voice ids fall back to the default voice.
        let bad = apply_settings_patch(&cur, &json!({"tts_voice": "af_heart"}));
        assert_eq!(bad.tts_voice, "af_bella");
        for voice in ["af_bella", "am_michael", "bf_emma", "am_onyx", "bm_george"] {
            let ok = apply_settings_patch(&cur, &json!({"tts_voice": voice}));
            assert_eq!(ok.tts_voice, voice);
        }
    }

    #[test]
    fn invalid_saved_tts_voice_loads_default() {
        let path = std::env::temp_dir().join(format!(
            "sidekick-settings-{}.json",
            uuid::Uuid::new_v4()
        ));
        std::fs::write(
            &path,
            json!({"tts_voice": "af_heart", "tts_muted": true}).to_string(),
        )
        .unwrap();
        let loaded = load_settings(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded.tts_voice, "af_bella");
        assert!(loaded.tts_muted);
    }

    #[test]
    fn saved_tts_settings_round_trip() {
        let path = std::env::temp_dir().join(format!(
            "sidekick-settings-{}.json",
            uuid::Uuid::new_v4()
        ));
        let cur = Settings::default();
        let next = apply_settings_patch(&cur, &json!({"tts_voice": "bm_george", "tts_muted": true}));
        save_settings(&path, &next);
        let raw = std::fs::read_to_string(&path).unwrap();
        let loaded = load_settings(&path);
        let _ = std::fs::remove_file(&path);
        assert!(raw.contains("\"tts_voice\": \"bm_george\""));
        assert!(raw.contains("\"tts_muted\": true"));
        assert_eq!(loaded.tts_voice, "bm_george");
        assert!(loaded.tts_muted);
    }

    #[test]
    fn tts_voice_list_has_exactly_five_ids() {
        assert_eq!(crate::tts::VOICE_IDS.len(), 5);
        assert!(crate::tts::is_valid_voice("bm_george"));
        assert!(!crate::tts::is_valid_voice("af_heart"));
    }

    #[test]
    fn defaults_are_local_and_cloud_off() {
        let s = Settings::default();
        assert_eq!(s.model_mode, "local");
        assert_eq!(s.active_local, "qwen3-vl-8b");
        assert!(!s.cloud_ack);
        assert_eq!(s.cloud_keys.len(), 0);
        assert!(!s.setup_done);
    }

    #[test]
    fn setup_done_can_be_marked() {
        let cur = Settings::default();
        let next = apply_settings_patch(&cur, &json!({"setup_done": true}));
        assert!(next.setup_done);
    }

    #[test]
    fn bad_confirm_mode_falls_back() {
        let cur = Settings::default();
        let next = apply_settings_patch(&cur, &json!({"confirm_mode": "yolo", "max_steps": 0}));
        assert_eq!(next.confirm_mode, "risky");
        assert_eq!(next.max_steps, 1);
    }

    #[test]
    fn status_serializes_snake_case() {
        let v = serde_json::to_value(Status::WaitingConfirm).unwrap();
        assert_eq!(v, json!("waiting_confirm"));
    }

    #[test]
    fn settings_round_trip() {
        let mut s = Settings::default();
        s.model_mode = "cloud".into();
        s.cloud_ack = true;
        s.active_provider = "gemini".into();
        s.active_cloud_model = "gemini-3.8-flash".into();
        s.cloud_keys.push(CloudKeyMeta {
            id: "k1".into(),
            provider: "gemini".into(),
            name: "Gemini – work".into(),
            last4: "9f2a".into(),
            enabled: true,
            created_at: "1767000000".into(),
        });
        s.cloud_tests.insert(
            "gemini".into(),
            CloudTestResult { ok: true, vision: true, kind: "ok".into(), latency_ms: 800, message: "ok".into() },
        );
        let text = serde_json::to_string(&s).unwrap();
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(s, back);
    }

    #[test]
    fn old_settings_file_without_new_fields_loads() {
        let old = json!({"always_on_top": true, "confirm_mode": "all", "panel_width": 500, "cloud": {"base_url": "https://x", "api_key": "should not load"}});
        let s: Settings = serde_json::from_value(old).unwrap();
        assert_eq!(s.confirm_mode, "all");
        assert_eq!(s.model_mode, "local");
        let serialized = serde_json::to_string(&s).unwrap();
        assert!(!serialized.contains("should not load"));
        assert!(!serialized.contains("api_key"));
    }
}
