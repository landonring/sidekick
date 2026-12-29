// Spoken replies: Kokoro text-to-speech through the local engine, played with
// macOS `afplay`. Automatic speech follows the saved TTS voice and mute setting.
// The floating icon shows the same reply text while this plays.
use crate::engine;
use crate::model::*;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

pub const DEFAULT_VOICE: &str = "af_bella";

/// The five voices exposed by the engine. Keep in sync with engine/tts.py.
pub const VOICE_IDS: [&str; 5] = [
    "af_bella",
    "am_michael",
    "bf_emma",
    "am_onyx",
    "bm_george",
];

pub fn is_valid_voice(id: &str) -> bool {
    VOICE_IDS.contains(&id)
}

type ChildSlot = Arc<Mutex<Option<Child>>>;

struct SpeakerState {
    /// Bumped whenever a newer line starts or speech is stopped.
    generation: u64,
    /// True while a line is being synthesized or played (and not yet stopped).
    active: bool,
    playing: bool,
    text: String,
    child: Option<ChildSlot>,
}

static SPEAKER: OnceLock<Mutex<SpeakerState>> = OnceLock::new();
static LAST_AUTO_ERROR: OnceLock<Mutex<Option<(String, Instant)>>> = OnceLock::new();

fn speaker() -> &'static Mutex<SpeakerState> {
    SPEAKER.get_or_init(|| {
        Mutex::new(SpeakerState {
            generation: 0,
            active: false,
            playing: false,
            text: String::new(),
            child: None,
        })
    })
}

fn emit_state(app: &AppHandle, speaking: bool, text: &str, error: Option<&str>) {
    let mut payload = json!({
        "speaking": speaking,
        "text": text,
    });
    if let Some(err) = error {
        payload["error"] = json!(err);
    }
    let _ = app.emit("tts-state", payload);
}

fn kill_slot(slot: ChildSlot) {
    if let Ok(mut guard) = slot.lock() {
        if let Some(child) = guard.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn current_generation() -> u64 {
    speaker().lock().map(|s| s.generation).unwrap_or(0)
}

/// Stop any spoken line right away (mute, new task, stop task, voice change,
/// or when the user starts hold-to-talk so the mic does not record Sidekick).
pub fn stop_speaking(app: &AppHandle) {
    let (slot, was_active, text) = {
        let mut st = match speaker().lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        st.generation = st.generation.wrapping_add(1);
        let slot = st.child.take();
        let was = st.active;
        let text = std::mem::take(&mut st.text);
        st.active = false;
        st.playing = false;
        (slot, was, text)
    };
    if let Some(slot) = slot {
        kill_slot(slot);
    }
    if was_active {
        emit_state(app, false, &text, None);
    }
}

/// Clear the active flag for one speech generation, if it is still the newest.
fn clear_active(gen: u64) {
    let mut st = match speaker().lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    if st.generation == gen {
        st.active = false;
        st.playing = false;
        st.text.clear();
        st.child = None;
    }
}

fn temp_wav_path() -> PathBuf {
    std::env::temp_dir().join(format!(
        "sidekick-tts-{}-{}.wav",
        std::process::id(),
        uuid::Uuid::new_v4()
    ))
}

fn remove_file(path: &PathBuf) {
    let _ = std::fs::remove_file(path);
}

fn note_auto_error(app: &AppHandle, error: &str) {
    let now = Instant::now();
    let should_notify = {
        let lock = LAST_AUTO_ERROR.get_or_init(|| Mutex::new(None));
        let mut guard = match lock.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        let notify = match guard.as_ref() {
            Some((last, at)) => last != error || now.duration_since(*at) > Duration::from_secs(120),
            None => true,
        };
        if notify {
            *guard = Some((error.to_string(), now));
        }
        notify
    };
    emit_state(app, false, "", Some(error));
    if should_notify {
        let _ = app.emit(
            "bar-notice",
            json!({"text": "Voice unavailable. Check Settings > Voice."}),
        );
    }
}

/// Fetch one spoken line from the engine and play it with `afplay`.
///
/// `voice` is the saved setting when `None`; `speed` is an optional multiplier.
/// Manual calls (the Test voice button) play even when automatic replies are
/// muted. Returns when playback ends, is stopped by a newer line, or fails.
pub async fn speak_now(
    app: &AppHandle,
    text: &str,
    voice: Option<&str>,
    speed: Option<f64>,
    automatic: bool,
) -> Result<Value, String> {
    let text = text.trim().to_string();
    if text.is_empty() {
        return Ok(json!({"ok": true, "skipped": true}));
    }
    if automatic {
        let shared = app.state::<Shared>();
        let muted = shared.settings.lock().map(|s| s.tts_muted).unwrap_or(false);
        if muted {
            return Ok(json!({"ok": true, "muted": true}));
        }
    }

    // Start a new generation and stop the previous line before synthesizing.
    // "Speaking" begins now (during synthesis too) so the bar keeps the reply
    // text visible from the first moment of speech until the audio ends.
    let gen = {
        let (old_slot, was_active, generation) = {
            let mut st = match speaker().lock() {
                Ok(g) => g,
                Err(e) => e.into_inner(),
            };
            st.generation = st.generation.wrapping_add(1);
            let generation = st.generation;
            let old_slot = st.child.take();
            let was = st.active;
            st.active = true;
            st.playing = false;
            st.text = text.clone();
            st.child = None;
            (old_slot, was, generation)
        };
        if let Some(slot) = old_slot {
            kill_slot(slot);
        }
        if was_active {
            emit_state(app, false, "", None);
        }
        emit_state(app, true, &text, None);
        generation
    };

    let shared = app.state::<Shared>();
    let saved_voice = shared
        .settings
        .lock()
        .map(|s| s.tts_voice.clone())
        .unwrap_or_else(|_| DEFAULT_VOICE.to_string());
    let token_voice = voice
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or(saved_voice);
    let wav = match engine::engine_tts_fetch(shared.inner(), &text, &token_voice, speed).await {
        Ok(bytes) => bytes,
        Err(err) => {
            if current_generation() == gen {
                clear_active(gen);
                if automatic {
                    note_auto_error(app, &err);
                } else {
                    emit_state(app, false, "", Some(&err));
                }
                return Err(err);
            }
            return Ok(json!({"ok": true, "superseded": true}));
        }
    };

    if current_generation() != gen {
        return Ok(json!({"ok": true, "superseded": true}));
    }
    if automatic {
        let muted = app
            .state::<Shared>()
            .settings
            .lock()
            .map(|s| s.tts_muted)
            .unwrap_or(false);
        if muted {
            clear_active(gen);
            emit_state(app, false, "", None);
            return Ok(json!({"ok": true, "muted": true}));
        }
    }

    let path = temp_wav_path();
    if let Err(err) = std::fs::write(&path, &wav) {
        let message = format!("Could not save the spoken reply: {err}");
        clear_active(gen);
        if automatic {
            note_auto_error(app, &message);
        } else {
            emit_state(app, false, "", Some(&message));
        }
        return Err(message);
    }

    let mut command = std::process::Command::new("/usr/bin/afplay");
    command
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = match command.spawn() {
        Ok(c) => c,
        Err(err) => {
            remove_file(&path);
            let message = format!("Could not play the spoken reply: {err}");
            clear_active(gen);
            if automatic {
                note_auto_error(app, &message);
            } else {
                emit_state(app, false, "", Some(&message));
            }
            return Err(message);
        }
    };
    let slot: ChildSlot = Arc::new(Mutex::new(Some(child)));

    // Register the player only if this line is still the newest one.
    {
        let mut st = match speaker().lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        if st.generation != gen {
            drop(st);
            kill_slot(slot);
            remove_file(&path);
            return Ok(json!({"ok": true, "superseded": true}));
        }
        st.child = Some(slot.clone());
        st.playing = true;
        st.text = text.clone();
    }
    emit_state(app, true, &text, None);

    let result = loop {
        let exit = {
            let mut st = match speaker().lock() {
                Ok(g) => g,
                Err(e) => e.into_inner(),
            };
            if st.generation != gen {
                break None;
            }
            let mut guard = match slot.lock() {
                Ok(g) => g,
                Err(e) => e.into_inner(),
            };
            match guard.as_mut() {
                Some(child) => match child.try_wait() {
                    Ok(Some(status)) => Some(status.code()),
                    Ok(None) => None,
                    Err(_) => Some(None),
                },
                None => Some(None),
            }
        };
        if let Some(code) = exit {
            let mut st = match speaker().lock() {
                Ok(g) => g,
                Err(e) => e.into_inner(),
            };
            if st.generation == gen {
                st.active = false;
                st.playing = false;
                st.text.clear();
                st.child = None;
                drop(st);
                emit_state(app, false, &text, None);
            }
            break Some(code);
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    };

    remove_file(&path);
    match result {
        None => Ok(json!({"ok": true, "stopped": true})),
        Some(Some(code)) if code != 0 => {
            let message = format!("Could not play the spoken reply (afplay exited with code {code}).");
            if automatic {
                note_auto_error(app, &message);
            } else {
                emit_state(app, false, "", Some(&message));
            }
            Err(message)
        }
        _ => Ok(json!({"ok": true, "played": true, "voice": token_voice})),
    }
}

fn spawn_auto(app: AppHandle, text: String) {
    tauri::async_runtime::spawn(async move {
        let _ = speak_now(&app, &text, None, None, true).await;
    });
}

/// Speak the same lines the floating icon shows: action say lines, questions,
/// and the final reply. Never blocks the agent or breaks the task.
pub fn on_task_event(app: &AppHandle, payload: &Value) {
    let kind = payload.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "plan" => stop_speaking(app),
        "action" => {
            let action = payload.get("action");
            let act = action
                .and_then(|a| a.get("action"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if act == "ask" {
                return;
            }
            let say = payload
                .get("say")
                .or_else(|| action.and_then(|a| a.get("say")))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if !say.is_empty() {
                spawn_auto(app.clone(), say);
            }
        }
        "question" => {
            let question = payload
                .get("question")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if !question.is_empty() {
                spawn_auto(app.clone(), question);
            }
        }
        "done" => {
            let ok = payload.get("ok").and_then(Value::as_bool).unwrap_or(false);
            let summary = payload
                .get("summary")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if ok && !summary.is_empty() && summary != "Stopped." {
                spawn_auto(app.clone(), summary);
            }
        }
        _ => {}
    }
}

/// Stop speech when a setting that changes how replies sound changes.
pub fn on_settings_changed(app: &AppHandle, old: &Settings, new: &Settings) {
    if (new.tts_muted && !old.tts_muted) || new.tts_voice != old.tts_voice {
        stop_speaking(app);
    }
}
