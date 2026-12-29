// Hold-to-talk key: holding one modifier key anywhere does the same as
// holding the Sidekick icon (starts voice, release sends). The key is chosen
// in Settings (hold_key: cmd | opt | ctrl | shift | off).
use crate::model::Shared;
use serde_json::json;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

/// Same small hold delay as the icon so a quick shortcut (Cmd+C) does not talk.
pub const HOLD_MS: Duration = Duration::from_millis(180);

// CoreGraphics CGEventFlags modifier bits.
const FLAG_SHIFT: u64 = 1 << 17;
const FLAG_CTRL: u64 = 1 << 18;
const FLAG_OPT: u64 = 1 << 19;
const FLAG_CMD: u64 = 1 << 20;
const ALL_MODS: u64 = FLAG_SHIFT | FLAG_CTRL | FLAG_OPT | FLAG_CMD;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    // kCGEventSourceStateCombinedSessionState = 0
    fn CGEventSourceFlagsState(state: u32) -> u64;
    fn CGEventSourceKeyState(state: u32, key: u16) -> bool;
}

/// True when any non-modifier key is down. Used while the hold key is down to
/// suppress shortcuts such as Cmd+C or Cmd+Tab (and stop a voice clip if the
/// user starts pressing other keys).
fn any_other_key_down() -> bool {
    // Key codes 54..=63 are the modifier keys; all others are regular keys.
    (0u16..128).any(|code| {
        !(54..=63).contains(&code) && unsafe { CGEventSourceKeyState(0, code) }
    })
}

pub fn normalize_hold_key(value: &str) -> String {
    let v = value.trim().to_lowercase();
    match v.as_str() {
        "cmd" | "command" | "meta" | "super" => "cmd".to_string(),
        "opt" | "option" | "alt" => "opt".to_string(),
        "ctrl" | "control" => "ctrl".to_string(),
        "shift" => "shift".to_string(),
        "off" | "none" => "off".to_string(),
        _ => "cmd".to_string(),
    }
}

fn mask_for(key: &str) -> u64 {
    match key {
        "cmd" => FLAG_CMD,
        "opt" => FLAG_OPT,
        "ctrl" => FLAG_CTRL,
        "shift" => FLAG_SHIFT,
        _ => 0,
    }
}

/// True when exactly the chosen modifier is held and no other modifier is held.
pub fn selected_held(key: &str, flags: u64) -> bool {
    let mask = mask_for(key);
    if mask == 0 {
        return false;
    }
    flags & mask != 0 && flags & (ALL_MODS & !mask) == 0
}

/// Pure edge detector: turns modifier state into "down" / "up" events.
#[derive(Default)]
pub struct HoldState {
    key: String,
    since: Option<Instant>,
    active: bool,
}

impl HoldState {
    pub fn step(&mut self, key: &str, held: bool, now: Instant) -> Option<&'static str> {
        if self.active && (key == "off" || !held || self.key != key) {
            self.active = false;
            self.since = None;
            self.key = key.to_string();
            return Some("up");
        }
        if key == "off" || !held {
            self.since = None;
            self.key = key.to_string();
            return None;
        }
        if self.key != key {
            self.key = key.to_string();
            self.since = Some(now);
            return None;
        }
        if self.since.is_none() {
            self.since = Some(now);
        }
        if !self.active {
            if let Some(started) = self.since {
                if now.duration_since(started) >= HOLD_MS {
                    self.active = true;
                    return Some("down");
                }
            }
        }
        None
    }
}

/// Watch the chosen modifier key and emit `hold-key` {"state":"down|up"}.
pub async fn monitor(app: AppHandle) {
    let mut state = HoldState::default();
    // A modifier that was part of a shortcut stays suppressed until it is let go.
    let mut suppressed = false;
    loop {
        tokio::time::sleep(Duration::from_millis(35)).await;
        let key = {
            let shared = app.state::<Shared>();
            let s = shared.settings.lock().unwrap();
            normalize_hold_key(&s.hold_key)
        };
        // Flags come from the user session, so it works while Sidekick is in
        // the background and does not need the app to be focused.
        let flags = unsafe { CGEventSourceFlagsState(0) };
        let mask = mask_for(&key);
        let raw_modifier = mask != 0 && (flags & mask) != 0;
        if !raw_modifier {
            suppressed = false;
        } else if !selected_held(&key, flags) || any_other_key_down() {
            // Another modifier or any regular key is down too: this is a shortcut.
            suppressed = true;
        }
        let held = raw_modifier && !suppressed;
        if let Some(ev) = state.step(&key, held, Instant::now()) {
            let _ = app.emit("hold-key", json!({"state": ev, "key": key}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_hold_keys() {
        assert_eq!(normalize_hold_key("command"), "cmd");
        assert_eq!(normalize_hold_key("OPT"), "opt");
        assert_eq!(normalize_hold_key("control"), "ctrl");
        assert_eq!(normalize_hold_key("shift"), "shift");
        assert_eq!(normalize_hold_key("off"), "off");
        assert_eq!(normalize_hold_key("capslock"), "cmd");
        assert_eq!(normalize_hold_key(""), "cmd");
    }

    #[test]
    fn only_the_exact_modifier_is_held() {
        assert!(selected_held("cmd", FLAG_CMD));
        assert!(!selected_held("cmd", FLAG_CMD | FLAG_SHIFT));
        assert!(selected_held("opt", FLAG_OPT));
        assert!(selected_held("ctrl", FLAG_CTRL));
        assert!(selected_held("shift", FLAG_SHIFT));
        assert!(!selected_held("off", FLAG_CMD));
        assert!(!selected_held("cmd", 0));
    }

    #[test]
    fn hold_needs_delay_and_emits_one_down_and_up() {
        let mut st = HoldState::default();
        let t0 = Instant::now();
        assert_eq!(st.step("cmd", true, t0), None);
        assert_eq!(st.step("cmd", true, t0 + Duration::from_millis(100)), None);
        assert_eq!(st.step("cmd", true, t0 + HOLD_MS), Some("down"));
        assert_eq!(st.step("cmd", true, t0 + HOLD_MS + Duration::from_millis(30)), None);
        assert_eq!(st.step("cmd", false, t0 + Duration::from_millis(300)), Some("up"));
        assert_eq!(st.step("cmd", false, t0 + Duration::from_millis(400)), None);
    }

    #[test]
    fn quick_tap_does_not_fire() {
        let mut st = HoldState::default();
        let t0 = Instant::now();
        assert_eq!(st.step("cmd", true, t0), None);
        assert_eq!(st.step("cmd", false, t0 + Duration::from_millis(80)), None);
        assert_eq!(st.step("cmd", true, t0 + Duration::from_millis(200)), None);
        assert_eq!(st.step("cmd", true, t0 + Duration::from_millis(300)), None);
        assert_eq!(st.step("cmd", true, t0 + Duration::from_millis(380)), Some("down"));
    }

    #[test]
    fn off_key_never_fires_and_switch_emits_up() {
        let mut st = HoldState::default();
        let t0 = Instant::now();
        assert_eq!(st.step("off", true, t0), None);
        assert_eq!(st.step("off", true, t0 + HOLD_MS * 2), None);
        let mut st2 = HoldState::default();
        assert_eq!(st2.step("cmd", true, t0), None);
        assert_eq!(st2.step("cmd", true, t0 + HOLD_MS), Some("down"));
        assert_eq!(st2.step("opt", true, t0 + HOLD_MS + Duration::from_millis(40)), Some("up"));
    }
}
