// Cloud providers, Keychain-backed key lists, multi-key config push, live tests.
// Secrets live only in the macOS Keychain and in memory. They are sent only to
// the local engine (127.0.0.1) for requests to the provider's own API address.
use crate::engine;
use crate::model::*;
use serde_json::{json, Value};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};

pub const KEYCHAIN_SERVICE: &str = "app.sidekick.desktop.cloudkeys";

pub const GEMINI_QUOTA_NOTE: &str = "Gemini free limits are counted per Google project. Two keys from the same project share one limit, so backups will not add quota. To get more free use, each key needs its own project in Google AI Studio.";

const PROVIDER_IDS: [&str; 5] = ["gemini", "groq", "openai", "openrouter", "custom"];

fn kc_store(service: &str, id: &str, secret: &str) -> Result<(), String> {
    security_framework::passwords::set_generic_password(service, id, secret.as_bytes())
        .map_err(|e| format!("Could not save the key in the macOS Keychain: {e}"))
}

fn kc_read(service: &str, id: &str) -> Result<String, String> {
    let bytes = security_framework::passwords::get_generic_password(service, id)
        .map_err(|e| format!("Could not read the key from the macOS Keychain: {e}"))?;
    String::from_utf8(bytes.to_vec()).map_err(|_| "The saved key is not valid text.".to_string())
}

fn kc_delete(service: &str, id: &str) -> Result<(), String> {
    match security_framework::passwords::delete_generic_password(service, id) {
        Ok(()) => Ok(()),
        Err(e) => {
            let msg = e.to_string().to_lowercase();
            // Already gone: removing is idempotent.
            if msg.contains("not found") || msg.contains("-25300") || msg.contains("could not be found") {
                Ok(())
            } else {
                Err(format!("Could not delete the key from the macOS Keychain: {e}"))
            }
        }
    }
}

pub fn keychain_store(id: &str, secret: &str) -> Result<(), String> {
    kc_store(KEYCHAIN_SERVICE, id, secret)
}

pub fn keychain_read(id: &str) -> Result<String, String> {
    kc_read(KEYCHAIN_SERVICE, id)
}

pub fn keychain_delete(id: &str) -> Result<(), String> {
    kc_delete(KEYCHAIN_SERVICE, id)
}

fn now_epoch() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_default()
}

fn last4(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    let start = chars.len().saturating_sub(4);
    chars[start..].iter().collect()
}

fn valid_provider(provider: &str) -> bool {
    PROVIDER_IDS.contains(&provider)
}

/// If cloud mode is on but the active provider has no enabled key, fall back to
/// local mode so the app never sits on a dead cloud selection.
fn ensure_cloud_selection_valid(settings: &mut Settings) {
    if settings.model_mode == "cloud" {
        let count = settings
            .cloud_keys
            .iter()
            .filter(|k| k.provider == settings.active_provider && k.enabled)
            .count();
        if count == 0 {
            settings.model_mode = "local".into();
        }
    }
}

/// Read enabled keys of the active provider from the Keychain, in display order.
/// Each key carries its visible list number ("key 2") so fallback notes match
/// the numbers the user sees, even when a key is turned off.
fn active_provider_keys(settings: &Settings) -> Vec<Value> {
    let mut keys = Vec::new();
    let mut number = 0usize;
    for k in settings.cloud_keys.iter().filter(|k| k.provider == settings.active_provider) {
        number += 1;
        if !k.enabled {
            continue;
        }
        if let Ok(secret) = keychain_read(&k.id) {
            keys.push(json!({
                "id": k.id,
                "name": k.name,
                "key": secret,
                "label": format!("key {}", number),
            }));
        }
    }
    keys
}

/// Tell the local engine which model to use. In cloud mode it gets the active
/// provider, model, base URL (custom only) and the enabled keys in fallback order.
pub async fn push_cloud_config(app: &AppHandle) {
    let shared = app.state::<Shared>();
    let settings = {
        let s = shared.settings.lock().unwrap().clone();
        s
    };
    let provider = settings.active_provider.trim().to_lowercase();
    let cloud_on = settings.model_mode == "cloud" && settings.cloud_ack && valid_provider(&provider);
    let keys = if cloud_on { active_provider_keys(&settings) } else { Vec::new() };
    let active = cloud_on && !keys.is_empty();
    let model = if active { settings.active_cloud_model.clone() } else { String::new() };
    let base_url = if active && provider == "custom" {
        settings.custom_cloud.base_url.clone()
    } else {
        String::new()
    };
    let body = json!({
        "active": active,
        "provider": if active { provider } else { String::new() },
        "model": model,
        "keys": keys,
        "base_url": base_url,
    });
    if let Ok(v) = engine::engine_request(shared.inner(), reqwest::Method::POST, "/cloud/config", Some(body)).await {
        if let Some(b) = v.get("backend") {
            let mut e = shared.engine.lock().unwrap();
            let cur = e.backend.clone();
            e.backend = b.get("name").and_then(|x| x.as_str()).unwrap_or(&cur).to_string();
            e.ready = b.get("ready").and_then(|x| x.as_bool()).unwrap_or(e.ready);
            e.error = b.get("error").and_then(|x| x.as_str()).map(|s| s.to_string());
        }
    }
    // Local mode: make sure the engine's "vision" role matches the picked local model.
    if settings.model_mode == "local" {
        let body = json!({"vision": settings.active_local});
        let _ = engine::engine_request(shared.inner(), reqwest::Method::POST, "/models/active", Some(body)).await;
    }
    emit_state(app, &shared);
}

async fn push_and_emit(app: &AppHandle) -> Value {
    push_cloud_config(app).await;
    let shared = app.state::<Shared>();
    emit_state(app, &shared);
    shared.snapshot()
}

/// Move a legacy plain-file cloud key into the Keychain (one time) and scrub any
/// old cloud key from engine-settings.json.
pub fn migrate_legacy(settings: &mut Settings, settings_path: &Path, support_dir: &Path) {
    // 1. settings.json: move cloud.api_key to the Keychain, then drop the block.
    let raw = std::fs::read_to_string(settings_path).ok();
    if let Some(text) = raw {
        let parsed: Option<Value> = serde_json::from_str(&text).ok();
        let has_legacy = parsed.as_ref().and_then(|v| v.get("cloud")).is_some();
        if has_legacy {
            if let Some(cloud) = parsed.as_ref().and_then(|v| v.get("cloud")).and_then(|c| c.as_object()) {
                let key = cloud.get("api_key").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                let base = cloud.get("base_url").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                let model = cloud.get("model").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                if key.len() >= 8 && base.starts_with("https://") {
                    let id = uuid::Uuid::new_v4().to_string();
                    if keychain_store(&id, &key).is_err() {
                        // Keychain write failed: leave the old files alone so the
                        // user's key is not lost.
                        return;
                    }
                    settings.cloud_keys.push(CloudKeyMeta {
                        id,
                        provider: "custom".into(),
                        name: "Migrated key".into(),
                        last4: last4(&key),
                        enabled: true,
                        created_at: now_epoch(),
                    });
                    settings.custom_cloud = CustomCloud { base_url: base, model };
                }
            }
            save_settings(settings_path, settings);
        }
    }
    // 2. engine-settings.json: remove the old "cloud" block (key on disk).
    let eng_path = support_dir.join("engine-settings.json");
    if let Ok(text) = std::fs::read_to_string(&eng_path) {
        if let Ok(mut v) = serde_json::from_str::<Value>(&text) {
            let removed = v
                .as_object_mut()
                .map(|obj| obj.remove("cloud").is_some())
                .unwrap_or(false);
            if removed {
                if let Ok(t) = serde_json::to_string_pretty(&v) {
                    let _ = std::fs::write(&eng_path, t);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn cloud_providers(app: AppHandle) -> Result<Value, String> {
    let shared = app.state::<Shared>();
    engine::engine_request(shared.inner(), reqwest::Method::GET, "/cloud/providers", None).await
}

#[tauri::command]
pub async fn cloud_keys_add(
    app: AppHandle,
    provider: String,
    name: String,
    key: String,
) -> Result<Value, String> {
    let provider = provider.trim().to_lowercase();
    if !valid_provider(&provider) {
        return Err("Unknown cloud provider.".into());
    }
    let secret = key.trim().to_string();
    if secret.chars().count() < 8 {
        return Err("That key looks too short. Paste the whole key.".into());
    }
    if secret.contains('\n') || secret.contains('\r') || secret.contains(' ') {
        return Err("The key must be one line with no spaces.".into());
    }
    let existing_count = {
        let shared = app.state::<Shared>();
        let s = shared.settings.lock().unwrap();
        s.cloud_keys.iter().filter(|k| k.provider == provider).count()
    };
    let id = uuid::Uuid::new_v4().to_string();
    keychain_store(&id, &secret)?;
    let clean_name: String = {
        let n = name.trim();
        if n.is_empty() {
            format!("Key {}", existing_count + 1)
        } else {
            n.chars().take(60).collect()
        }
    };
    let meta = CloudKeyMeta {
        id,
        provider: provider.clone(),
        name: clean_name,
        last4: last4(&secret),
        enabled: true,
        created_at: now_epoch(),
    };
    {
        let shared = app.state::<Shared>();
        let mut s = shared.settings.lock().unwrap();
        s.cloud_keys.push(meta);
        save_settings(&shared.settings_path, &s);
    }
    let quota_note = if provider == "gemini" && existing_count >= 1 {
        Some(GEMINI_QUOTA_NOTE.to_string())
    } else {
        None
    };
    let snapshot = push_and_emit(&app).await;
    Ok(json!({"state": snapshot, "quota_note": quota_note}))
}

#[tauri::command]
pub async fn cloud_keys_update(app: AppHandle, id: String, patch: Value) -> Result<Value, String> {
    {
        let shared = app.state::<Shared>();
        let mut s = shared.settings.lock().unwrap();
        let Some(k) = s.cloud_keys.iter_mut().find(|k| k.id == id) else {
            return Err("That key was not found.".into());
        };
        if let Some(name) = patch.get("name").and_then(|v| v.as_str()) {
            let n = name.trim();
            if !n.is_empty() {
                k.name = n.chars().take(60).collect();
            }
        }
        if let Some(enabled) = patch.get("enabled").and_then(|v| v.as_bool()) {
            k.enabled = enabled;
        }
        ensure_cloud_selection_valid(&mut s);
        save_settings(&shared.settings_path, &s);
    }
    Ok(push_and_emit(&app).await)
}

#[tauri::command]
pub async fn cloud_keys_remove(app: AppHandle, id: String) -> Result<Value, String> {
    {
        let shared = app.state::<Shared>();
        let mut s = shared.settings.lock().unwrap();
        let Some(pos) = s.cloud_keys.iter().position(|k| k.id == id) else {
            return Err("That key was not found.".into());
        };
        let key_id = s.cloud_keys[pos].id.clone();
        // Deleting from the Keychain first: if this fails, keep the list entry
        // so the user can try again.
        keychain_delete(&key_id)?;
        s.cloud_keys.remove(pos);
        ensure_cloud_selection_valid(&mut s);
        save_settings(&shared.settings_path, &s);
    }
    Ok(push_and_emit(&app).await)
}

#[tauri::command]
pub async fn cloud_keys_reorder(app: AppHandle, provider: String, ids: Vec<String>) -> Result<Value, String> {
    let provider = provider.trim().to_lowercase();
    {
        let shared = app.state::<Shared>();
        let mut s = shared.settings.lock().unwrap();
        let positions: Vec<usize> = s
            .cloud_keys
            .iter()
            .enumerate()
            .filter(|(_, k)| k.provider == provider)
            .map(|(i, _)| i)
            .collect();
        if positions.is_empty() {
            return Ok(shared.snapshot());
        }
        let mut ordered: Vec<CloudKeyMeta> = Vec::new();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        for id in &ids {
            if let Some(k) = s.cloud_keys.iter().find(|k| k.id == *id && k.provider == provider) {
                if seen.insert(id.clone()) {
                    ordered.push(k.clone());
                }
            }
        }
        // Keys missing from `ids` keep their relative order at the end.
        for pos in &positions {
            let k = &s.cloud_keys[*pos];
            if !seen.contains(&k.id) {
                ordered.push(k.clone());
            }
        }
        for (slot, k) in positions.iter().zip(ordered.into_iter()) {
            s.cloud_keys[*slot] = k;
        }
        save_settings(&shared.settings_path, &s);
    }
    Ok(push_and_emit(&app).await)
}

#[tauri::command]
pub async fn cloud_keys_test(app: AppHandle, id: String, model: Option<String>) -> Result<Value, String> {
    let (provider, base_url, model_name) = {
        let shared = app.state::<Shared>();
        let s = shared.settings.lock().unwrap();
        let Some(meta) = s.cloud_keys.iter().find(|k| k.id == id) else {
            return Err("That key was not found.".into());
        };
        let provider = meta.provider.clone();
        let arg_model = model.unwrap_or_default().trim().to_string();
        let fallback = if s.active_provider == provider {
            s.active_cloud_model.clone()
        } else if provider == "custom" {
            s.custom_cloud.model.clone()
        } else {
            String::new()
        };
        let chosen = if arg_model.is_empty() { fallback } else { arg_model };
        let base = if provider == "custom" {
            s.custom_cloud.base_url.clone()
        } else {
            String::new()
        };
        (provider, base, chosen)
    };
    let secret = keychain_read(&id)?;
    let body = json!({
        "provider": provider,
        "base_url": base_url,
        "model": model_name,
        "key": secret,
    });
    let shared = app.state::<Shared>();
    let res = engine::engine_request(shared.inner(), reqwest::Method::POST, "/cloud/test", Some(body)).await?;
    let result = CloudTestResult {
        ok: res.get("ok").and_then(|v| v.as_bool()).unwrap_or(false),
        vision: res.get("vision").and_then(|v| v.as_bool()).unwrap_or(false),
        kind: res.get("kind").and_then(|v| v.as_str()).unwrap_or("unknown").to_string(),
        latency_ms: res.get("latency_ms").and_then(|v| v.as_u64()).unwrap_or(0),
        message: res.get("message").and_then(|v| v.as_str()).unwrap_or("").to_string(),
    };
    {
        let mut s = shared.settings.lock().unwrap();
        s.cloud_tests.insert(provider.clone(), result.clone());
        save_settings(&shared.settings_path, &s);
    }
    emit_state(&app, &shared);
    Ok(json!({
        "ok": result.ok,
        "vision": result.vision,
        "kind": result.kind,
        "latency_ms": result.latency_ms,
        "message": result.message,
    }))
}

#[tauri::command]
pub async fn cloud_models_fetch(app: AppHandle, provider: String) -> Result<Value, String> {
    let provider = provider.trim().to_lowercase();
    if !valid_provider(&provider) {
        return Err("Unknown cloud provider.".into());
    }
    let (key_id, base_url) = {
        let shared = app.state::<Shared>();
        let s = shared.settings.lock().unwrap();
        let key = s
            .cloud_keys
            .iter()
            .filter(|k| k.provider == provider)
            .min_by_key(|k| if k.enabled { 0 } else { 1 })
            .cloned();
        let Some(key) = key else {
            return Err("Add a key for this provider first.".into());
        };
        let base = if provider == "custom" {
            s.custom_cloud.base_url.clone()
        } else {
            String::new()
        };
        (key.id, base)
    };
    let secret = keychain_read(&key_id)?;
    let body = json!({"provider": provider, "base_url": base_url, "model": "", "key": secret});
    let shared = app.state::<Shared>();
    engine::engine_request(shared.inner(), reqwest::Method::POST, "/cloud/models", Some(body)).await
}

// `rename_all = "snake_case"` keeps the JS arg name `base_url` (Tauri would
// otherwise expect `baseUrl`).
#[tauri::command(rename_all = "snake_case")]
pub async fn cloud_custom_set(app: AppHandle, base_url: String, model: String) -> Result<Value, String> {
    let base = base_url.trim().trim_end_matches('/').to_string();
    if !base.is_empty() {
        let low = base.to_lowercase();
        if !(low.starts_with("https://") || low.starts_with("http://127.0.0.1") || low.starts_with("http://localhost")) {
            return Err("Base URL must start with https:// (or point to localhost).".into());
        }
    }
    {
        let shared = app.state::<Shared>();
        let mut s = shared.settings.lock().unwrap();
        s.custom_cloud.base_url = base;
        s.custom_cloud.model = model.trim().chars().take(120).collect();
        save_settings(&shared.settings_path, &s);
    }
    Ok(push_and_emit(&app).await)
}

#[tauri::command]
pub async fn select_model(
    app: AppHandle,
    mode: String,
    local: Option<String>,
    provider: Option<String>,
    model: Option<String>,
    acknowledge: Option<bool>,
) -> Result<Value, String> {
    let mode = mode.trim().to_lowercase();
    match mode.as_str() {
        "local" => {
            let lid = local.unwrap_or_default().trim().to_string();
            if lid.is_empty() {
                return Err("Pick a local model first.".into());
            }
            {
                let shared = app.state::<Shared>();
                let mut s = shared.settings.lock().unwrap();
                s.model_mode = "local".into();
                s.active_local = lid.chars().take(80).collect();
                save_settings(&shared.settings_path, &s);
            }
        }
        "cloud" => {
            let prov = provider.unwrap_or_default().trim().to_lowercase();
            if !valid_provider(&prov) {
                return Err("Pick a cloud provider first.".into());
            }
            let model_name = model.unwrap_or_default().trim().to_string();
            let ack = acknowledge.unwrap_or(false);
            {
                let shared = app.state::<Shared>();
                let mut s = shared.settings.lock().unwrap();
                if !s.cloud_ack && !ack {
                    return Err("Read and accept the cloud notice before turning on a cloud model.".into());
                }
                let enabled = s.cloud_keys.iter().filter(|k| k.provider == prov && k.enabled).count();
                if enabled == 0 {
                    return Err(format!("Add an enabled key for {} first (Cloud & keys).", prov));
                }
                if model_name.is_empty() {
                    return Err("Pick a cloud model first.".into());
                }
                if prov == "custom" && s.custom_cloud.base_url.trim().is_empty() {
                    return Err("Set the base URL for the custom provider first.".into());
                }
                s.model_mode = "cloud".into();
                s.active_provider = prov;
                s.active_cloud_model = model_name.chars().take(120).collect();
                if ack {
                    s.cloud_ack = true;
                }
                save_settings(&shared.settings_path, &s);
            }
        }
        _ => return Err("Unknown model mode.".into()),
    }
    Ok(push_and_emit(&app).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keychain_round_trip() {
        let service = "app.sidekick.desktop.cloudkeys.test";
        let id = format!("test-{}", uuid::Uuid::new_v4());
        kc_store(service, &id, "super-secret-value-1234").expect("store");
        assert_eq!(kc_read(service, &id).expect("read"), "super-secret-value-1234");
        kc_delete(service, &id).expect("delete");
        assert!(kc_read(service, &id).is_err());
        // Deleting again is fine.
        kc_delete(service, &id).expect("delete twice");
    }

    #[test]
    fn last4_handles_short_and_unicode() {
        assert_eq!(last4("abcdefgh"), "efgh");
        assert_eq!(last4("abc"), "abc");
        assert_eq!(last4(""), "");
        assert_eq!(last4("ключ-1234"), "1234");
    }

    #[test]
    fn ensure_selection_falls_back_to_local_when_last_key_gone() {
        let mut s = Settings::default();
        s.model_mode = "cloud".into();
        s.active_provider = "gemini".into();
        s.cloud_keys = vec![CloudKeyMeta {
            id: "k1".into(),
            provider: "gemini".into(),
            name: "Gemini – work".into(),
            last4: "9f2a".into(),
            enabled: false,
            created_at: "0".into(),
        }];
        ensure_cloud_selection_valid(&mut s);
        assert_eq!(s.model_mode, "local");
        // With an enabled key it stays in cloud mode.
        s.cloud_keys[0].enabled = true;
        s.model_mode = "cloud".into();
        ensure_cloud_selection_valid(&mut s);
        assert_eq!(s.model_mode, "cloud");
    }

    #[test]
    fn legacy_migration_moves_key_to_keychain_and_scrubs_files() {
        let dir = std::env::temp_dir().join(format!("sidekick-migrate-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let settings_path = dir.join("settings.json");
        let legacy = json!({
            "confirm_mode": "risky",
            "cloud": {"base_url": "https://api.example.com/v1", "api_key": "legacy-secret-abcdef1234", "model": "m1"}
        });
        std::fs::write(&settings_path, legacy.to_string()).unwrap();
        let eng_path = dir.join("engine-settings.json");
        std::fs::write(&eng_path, json!({"active": {"vision": "qwen3-vl-8b"}, "cloud": {"api_key": "legacy-secret-abcdef1234"}}).to_string()).unwrap();

        let mut s: Settings = serde_json::from_value(legacy).unwrap();
        migrate_legacy(&mut s, &settings_path, &dir);
        assert_eq!(s.cloud_keys.len(), 1);
        assert_eq!(s.cloud_keys[0].provider, "custom");
        assert_eq!(s.cloud_keys[0].last4, "1234");
        assert_eq!(s.custom_cloud.base_url, "https://api.example.com/v1");
        assert_eq!(s.custom_cloud.model, "m1");
        // Secret is in the Keychain, not in either file.
        let migrated_id = s.cloud_keys[0].id.clone();
        assert_eq!(keychain_read(&migrated_id).unwrap(), "legacy-secret-abcdef1234");
        let settings_text = std::fs::read_to_string(&settings_path).unwrap();
        assert!(!settings_text.contains("legacy-secret"));
        assert!(!settings_text.contains("api_key"));
        let eng_text = std::fs::read_to_string(&eng_path).unwrap();
        assert!(!eng_text.contains("legacy-secret"));
        assert!(eng_text.contains("qwen3-vl-8b"));
        // Running again changes nothing.
        migrate_legacy(&mut s, &settings_path, &dir);
        assert_eq!(s.cloud_keys.len(), 1);
        keychain_delete(&migrated_id).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
