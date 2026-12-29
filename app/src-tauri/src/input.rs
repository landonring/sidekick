// Mouse and keyboard actions through CGEvent (needs Accessibility permission).
use crate::capture::{screen_geom, ScreenGeom};
use core_graphics::event::{
    CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGMouseButton,
};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use core_graphics::geometry::CGPoint;
use serde_json::Value;
use std::ffi::c_void;
use std::thread::sleep;
use std::time::Duration;

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    fn IsSecureEventInputEnabled() -> u8;
}

#[repr(C)]
struct CGPointRaw {
    x: f64,
    y: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayHideCursor(display: u32) -> i32;
    fn CGDisplayShowCursor(display: u32) -> i32;
    fn CGWarpMouseCursorPosition(pos: CGPointRaw) -> i32;
    fn CGEventCreate(source: *const c_void) -> *const c_void;
    fn CGEventGetLocation(event: *const c_void) -> CGPointRaw;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(cf: *const c_void);
}

fn pointer_position() -> Option<(f64, f64)> {
    unsafe {
        let ev = CGEventCreate(std::ptr::null());
        if ev.is_null() {
            return None;
        }
        let p = CGEventGetLocation(ev);
        CFRelease(ev);
        Some((p.x, p.y))
    }
}

/// Current pointer location as normalized 0..1000 screen coordinates.
pub fn pointer_norm(geom: &ScreenGeom) -> Option<(f64, f64)> {
    let (x, y) = pointer_position()?;
    let sw = geom.points_w.max(1.0);
    let sh = geom.points_h.max(1.0);
    Some((
        ((x / sw) * 1000.0).clamp(0.0, 1000.0),
        ((y / sh) * 1000.0).clamp(0.0, 1000.0),
    ))
}

/// Hide the real macOS pointer while an action runs, then put it back exactly
/// where the user left it. Only Sidekick's blue cursor tag is visible meanwhile.
pub struct HiddenCursor {
    pos: Option<(f64, f64)>,
}

impl HiddenCursor {
    pub fn hide() -> Self {
        let pos = pointer_position();
        unsafe {
            CGDisplayHideCursor(CGMainDisplayID());
        }
        Self { pos }
    }
}

impl Drop for HiddenCursor {
    fn drop(&mut self) {
        unsafe {
            if let Some((x, y)) = self.pos {
                CGWarpMouseCursorPosition(CGPointRaw { x, y });
            }
            CGDisplayShowCursor(CGMainDisplayID());
        }
    }
}

pub fn secure_input_enabled() -> bool {
    unsafe { IsSecureEventInputEnabled() != 0 }
}

/// App names people and models use -> the name macOS accepts for `open -a`.
pub fn canonical_app_name(app: &str) -> String {
    let raw = app.trim();
    let trimmed = if raw.len() > 4
        && raw.is_char_boundary(raw.len() - 4)
        && raw[raw.len() - 4..].eq_ignore_ascii_case(".app")
    {
        raw[..raw.len() - 4].trim()
    } else {
        raw
    };
    let low = trimmed.to_lowercase();
    let canonical = match low.as_str() {
        "apple maps" | "maps" => "Maps",
        "apple music" | "music" => "Music",
        "apple tv" | "tv" => "TV",
        "apple podcasts" | "podcasts" => "Podcasts",
        "system settings" | "system preferences" | "settings" => "System Settings",
        "app store" => "App Store",
        "messages" => "Messages",
        "mail" => "Mail",
        _ => trimmed,
    };
    canonical.to_string()
}

/// Open an app by its macOS name. Waits only for `open` to launch it; the
/// caller can poll for the window without a fixed long sleep.
pub fn open_app(app: &str) -> Result<(), String> {
    let app = app.trim();
    if app.is_empty() {
        return Err("No app name was given.".into());
    }
    let canonical = canonical_app_name(app);
    let status = std::process::Command::new("open")
        .arg("-a")
        .arg(&canonical)
        .status()
        .map_err(|e| format!("Could not open {app}: {e}"))?;
    if !status.success() {
        return Err(format!("Could not open {app}."));
    }
    Ok(())
}

/// Open a URL in a specific app (for example `maps://...` in Maps).
pub fn open_url_in_app(app: &str, url: &str) -> Result<(), String> {
    let canonical = canonical_app_name(app);
    let status = std::process::Command::new("open")
        .arg("-a")
        .arg(&canonical)
        .arg(url)
        .status()
        .map_err(|e| format!("Could not open {app}: {e}"))?;
    if !status.success() {
        return Err(format!("Could not open {app}."));
    }
    Ok(())
}

fn source() -> CGEventSource {
    CGEventSource::new(CGEventSourceStateID::HIDSystemState)
        .unwrap_or_else(|_| CGEventSource::new(CGEventSourceStateID::CombinedSessionState).unwrap())
}

fn post(event: &CGEvent) {
    event.post(CGEventTapLocation::HID);
}

/// Normalized (0..1000) screen coordinates to global points.
pub fn norm_to_point(nx: f64, ny: f64, geom: &ScreenGeom) -> CGPoint {
    let x = (nx / 1000.0).clamp(0.0, 1.0) * geom.points_w;
    let y = (ny / 1000.0).clamp(0.0, 1.0) * geom.points_h;
    CGPoint::new(x, y)
}

fn move_to(point: CGPoint, src: &CGEventSource) {
    if let Ok(ev) = CGEvent::new_mouse_event(src.clone(), CGEventType::MouseMoved, point, CGMouseButton::Left) {
        post(&ev);
    }
    sleep(Duration::from_millis(30));
}

fn click(point: CGPoint, button: CGMouseButton, down: CGEventType, up: CGEventType, clicks: i64) {
    let src = source();
    move_to(point, &src);
    for n in 1..=clicks {
        if let Ok(d) = CGEvent::new_mouse_event(src.clone(), down, point, button) {
            if clicks > 1 {
                d.set_integer_value_field(core_graphics::event::EventField::MOUSE_EVENT_CLICK_STATE, n as i64);
            }
            post(&d);
        }
        sleep(Duration::from_millis(20));
        if let Ok(u) = CGEvent::new_mouse_event(src.clone(), up, point, button) {
            if clicks > 1 {
                u.set_integer_value_field(core_graphics::event::EventField::MOUSE_EVENT_CLICK_STATE, n as i64);
            }
            post(&u);
        }
        sleep(Duration::from_millis(40));
    }
}

fn keycode(name: &str) -> Option<u16> {
    let k = name.trim().to_lowercase();
    let code = match k.as_str() {
        "a" => 0, "s" => 1, "d" => 2, "f" => 3, "h" => 4, "g" => 5, "z" => 6, "x" => 7,
        "c" => 8, "v" => 9, "b" => 11, "q" => 12, "w" => 13, "e" => 14, "r" => 15,
        "y" => 16, "t" => 17, "1" => 18, "2" => 19, "3" => 20, "4" => 21, "6" => 22,
        "5" => 23, "=" => 24, "9" => 25, "7" => 26, "-" => 27, "8" => 28, "0" => 29,
        "]" => 30, "o" => 31, "u" => 32, "[" => 33, "i" => 34, "p" => 35, "return" | "enter" => 36,
        "l" => 37, "j" => 38, "'" => 39, "k" => 40, ";" => 41, "\\" => 42, "," => 43,
        "/" => 44, "n" => 45, "m" => 46, "." => 47, "tab" => 48, "space" => 49, "`" => 50,
        "backspace" => 51, "esc" | "escape" => 53, "delete" | "del" => 117,
        "home" => 115, "end" => 119, "pageup" => 116, "pagedown" => 121,
        "left" => 123, "right" => 124, "down" => 125, "up" => 126,
        "f1" => 122, "f2" => 120, "f3" => 99, "f4" => 118, "f5" => 96, "f6" => 97,
        "f7" => 98, "f8" => 100, "f9" => 101, "f10" => 109, "f11" => 103, "f12" => 111,
        _ => return None,
    };
    Some(code)
}

fn modifier_flag(name: &str) -> Option<CGEventFlags> {
    match name.trim().to_lowercase().as_str() {
        "cmd" | "command" | "meta" => Some(CGEventFlags::CGEventFlagCommand),
        "shift" => Some(CGEventFlags::CGEventFlagShift),
        "opt" | "option" | "alt" => Some(CGEventFlags::CGEventFlagAlternate),
        "ctrl" | "control" => Some(CGEventFlags::CGEventFlagControl),
        _ => None,
    }
}

fn press_key(code: u16, flags: CGEventFlags) -> Result<(), String> {
    let src = source();
    let down = CGEvent::new_keyboard_event(src.clone(), code, true)
        .map_err(|_| "could not create key event".to_string())?;
    down.set_flags(flags);
    post(&down);
    sleep(Duration::from_millis(25));
    let up = CGEvent::new_keyboard_event(src, code, false)
        .map_err(|_| "could not create key event".to_string())?;
    up.set_flags(flags);
    post(&up);
    Ok(())
}

fn type_text(text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }
    let src = source();
    // Split on newlines and send Return separately (some apps ignore "\n" in set_string).
    for (i, part) in text.split('\n').enumerate() {
        if i > 0 {
            press_key(36, CGEventFlags::empty())?;
            sleep(Duration::from_millis(15));
        }
        if part.is_empty() {
            continue;
        }
        let down = CGEvent::new_keyboard_event(src.clone(), 0, true)
            .map_err(|_| "could not create text event".to_string())?;
        down.set_string(part);
        post(&down);
        sleep(Duration::from_millis(25));
        let up = CGEvent::new_keyboard_event(src.clone(), 0, false)
            .map_err(|_| "could not create text event".to_string())?;
        up.set_string(part);
        post(&up);
        sleep(Duration::from_millis(35));
    }
    Ok(())
}

fn num(action: &Value, key: &str, default: f64) -> f64 {
    action
        .get(key)
        .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
        .unwrap_or(default)
}

fn text(action: &Value, key: &str) -> String {
    action
        .get(key)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

/// Run one action. Coordinates in the action are normalized 0..1000.
pub fn execute_action(action: &Value, geom: &ScreenGeom) -> Result<String, String> {
    let kind = action
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    if matches!(kind.as_str(), "type" | "key" | "hotkey") && secure_input_enabled() {
        return Err("A password field is focused (secure input is on). Type it yourself, then continue.".into());
    }

    match kind.as_str() {
        "click" => {
            let p = norm_to_point(num(action, "x", 500.0), num(action, "y", 500.0), geom);
            click(p, CGMouseButton::Left, CGEventType::LeftMouseDown, CGEventType::LeftMouseUp, 1);
            Ok(format!("Clicked at {:.0}, {:.0}", p.x, p.y))
        }
        "double_click" => {
            let p = norm_to_point(num(action, "x", 500.0), num(action, "y", 500.0), geom);
            click(p, CGMouseButton::Left, CGEventType::LeftMouseDown, CGEventType::LeftMouseUp, 2);
            Ok(format!("Double-clicked at {:.0}, {:.0}", p.x, p.y))
        }
        "right_click" => {
            let p = norm_to_point(num(action, "x", 500.0), num(action, "y", 500.0), geom);
            click(p, CGMouseButton::Right, CGEventType::RightMouseDown, CGEventType::RightMouseUp, 1);
            Ok(format!("Right-clicked at {:.0}, {:.0}", p.x, p.y))
        }
        "drag" => {
            let a = norm_to_point(num(action, "x", 500.0), num(action, "y", 500.0), geom);
            let b = norm_to_point(num(action, "x2", 500.0), num(action, "y2", 500.0), geom);
            let src = source();
            move_to(a, &src);
            if let Ok(ev) = CGEvent::new_mouse_event(src.clone(), CGEventType::LeftMouseDown, a, CGMouseButton::Left) {
                post(&ev);
            }
            sleep(Duration::from_millis(60));
            let steps = 12;
            for i in 1..=steps {
                let t = i as f64 / steps as f64;
                let p = CGPoint::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
                if let Ok(ev) = CGEvent::new_mouse_event(src.clone(), CGEventType::LeftMouseDragged, p, CGMouseButton::Left) {
                    post(&ev);
                }
                sleep(Duration::from_millis(18));
            }
            if let Ok(ev) = CGEvent::new_mouse_event(src, CGEventType::LeftMouseUp, b, CGMouseButton::Left) {
                post(&ev);
            }
            Ok(format!("Dragged from {:.0},{:.0} to {:.0},{:.0}", a.x, a.y, b.x, b.y))
        }
        "scroll" => {
            let p = norm_to_point(num(action, "x", 500.0), num(action, "y", 500.0), geom);
            let src = source();
            move_to(p, &src);
            let amount = num(action, "amount", 5.0).clamp(1.0, 50.0) as i32;
            let dir = text(action, "direction").to_lowercase();
            let (v, h) = match dir.as_str() {
                "up" => (amount, 0),
                "left" => (0, amount),
                "right" => (0, -amount),
                _ => (-amount, 0),
            };
            let (wheel1, wheel2) = (v, h);
            let ev = CGEvent::new_scroll_event(
                src,
                core_graphics::event::ScrollEventUnit::LINE,
                2,
                wheel1,
                wheel2,
                0,
            )
            .map_err(|_| "could not create scroll event".to_string())?;
            post(&ev);
            Ok(format!("Scrolled {dir} by {amount}"))
        }
        "type" => {
            let t = text(action, "text");
            type_text(&t)?;
            let preview: String = t.chars().take(40).collect();
            Ok(format!("Typed: {preview}"))
        }
        "key" => {
            let k = text(action, "key");
            let code = keycode(&k).ok_or_else(|| format!("Unknown key: {k}"))?;
            press_key(code, CGEventFlags::empty())?;
            Ok(format!("Pressed {k}"))
        }
        "hotkey" => {
            let mut flags = CGEventFlags::empty();
            let mut code: Option<u16> = None;
            if let Some(arr) = action.get("keys").and_then(|v| v.as_array()) {
                for item in arr {
                    let name = item.as_str().unwrap_or("");
                    if let Some(f) = modifier_flag(name) {
                        flags |= f;
                    } else {
                        code = keycode(name);
                    }
                }
            }
            let code = code.ok_or_else(|| "No non-modifier key in hotkey".to_string())?;
            press_key(code, flags)?;
            Ok(format!("Hotkey: {}", text(action, "keys").trim()))
        }
        "open_app" => {
            let app = text(action, "app");
            open_app(&app)?;
            // The agent waits for the frontmost window separately; keep only
            // a tiny settle pause here.
            sleep(Duration::from_millis(150));
            Ok(format!("Opened {app}"))
        }
        "wait" => {
            let secs = num(action, "seconds", 1.0).clamp(0.2, 10.0);
            sleep(Duration::from_secs_f64(secs));
            Ok(format!("Waited {secs:.1}s"))
        }
        other => Err(format!("Unsupported action: {other}")),
    }
}

pub fn geom() -> ScreenGeom {
    screen_geom()
}

#[cfg(test)]
mod tests {
    use super::canonical_app_name;

    #[test]
    fn apple_app_aliases_map_to_real_app_names() {
        assert_eq!(canonical_app_name("Apple Maps"), "Maps");
        assert_eq!(canonical_app_name("apple maps.app"), "Maps");
        assert_eq!(canonical_app_name("Spotify"), "Spotify");
        assert_eq!(canonical_app_name("System Preferences"), "System Settings");
    }
}
