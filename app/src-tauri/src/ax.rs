// Read the frontmost app as a compact text list of UI elements (Accessibility).
// Runs inside the Sidekick process, so it uses Sidekick's Accessibility grant
// (a separate helper binary would need its own TCC permission).
use crate::capture::{accessibility_trusted, screen_geom};
use core_foundation::base::TCFType;
use core_foundation::string::CFString;
use core_graphics::window::{
    copy_window_info, kCGNullWindowID, kCGWindowBounds, kCGWindowLayer,
    kCGWindowListExcludeDesktopElements, kCGWindowListOptionOnScreenOnly, kCGWindowOwnerName,
    kCGWindowOwnerPID,
};
use std::collections::HashSet;
use std::ffi::c_void;

#[repr(C)]
struct CGPointF {
    x: f64,
    y: f64,
}

#[repr(C)]
struct CGSizeF {
    width: f64,
    height: f64,
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXUIElementCreateApplication(pid: i32) -> *const c_void;
    fn AXUIElementCreateSystemWide() -> *const c_void;
    fn AXUIElementSetMessagingTimeout(element: *const c_void, timeout: f32) -> i32;
    fn AXUIElementCopyAttributeValue(
        element: *const c_void,
        attribute: *const c_void,
        value: *mut *const c_void,
    ) -> i32;
    fn AXValueGetValue(value: *const c_void, kind: u32, value_ptr: *mut c_void) -> u8;
    fn AXValueGetTypeID() -> usize;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRetain(cf: *const c_void) -> *const c_void;
    fn CFRelease(cf: *const c_void);
    fn CFGetTypeID(cf: *const c_void) -> usize;
    fn CFArrayGetTypeID() -> usize;
    fn CFArrayGetCount(arr: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(arr: *const c_void, idx: isize) -> *const c_void;
    fn CFDictionaryGetTypeID() -> usize;
    fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(num: *const c_void, the_type: i32, value_ptr: *mut c_void) -> u8;
    fn CFStringGetTypeID() -> usize;
    fn CFStringGetCString(s: *const c_void, buf: *mut u8, max: isize, enc: u32) -> u8;
}

struct Item {
    role: String,
    label: String,
    value: String,
    x: i32,
    y: i32,
}

fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

unsafe fn cf_str(ptr: *const c_void) -> String {
    if ptr.is_null() || CFGetTypeID(ptr) != CFStringGetTypeID() {
        return String::new();
    }
    let mut buf = [0u8; 1024];
    if CFStringGetCString(ptr, buf.as_mut_ptr(), buf.len() as isize, 0x0800_0100) == 0 {
        return String::new();
    }
    let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..len]).to_string()
}

unsafe fn cf_num(ptr: *const c_void) -> Option<f64> {
    if ptr.is_null() || CFGetTypeID(ptr) != CFNumberGetTypeID() {
        return None;
    }
    let mut d = 0f64;
    if CFNumberGetValue(ptr, 13, &mut d as *mut f64 as *mut c_void) != 0 {
        Some(d)
    } else {
        None
    }
}

unsafe fn copy_attr(el: *const c_void, name: &str) -> Option<*const c_void> {
    let cf = CFString::new(name);
    let mut val: *const c_void = std::ptr::null();
    let err = AXUIElementCopyAttributeValue(
        el,
        cf.as_concrete_TypeRef() as *const c_void,
        &mut val,
    );
    if err == 0 && !val.is_null() {
        Some(val)
    } else {
        None
    }
}

unsafe fn attr_str(el: *const c_void, name: &str) -> String {
    match copy_attr(el, name) {
        Some(v) => {
            let s = cf_str(v);
            CFRelease(v);
            s
        }
        None => String::new(),
    }
}

unsafe fn attr_frame(el: *const c_void) -> Option<(f64, f64, f64, f64)> {
    let pv = copy_attr(el, "AXPosition")?;
    let sv = match copy_attr(el, "AXSize") {
        Some(v) => v,
        None => {
            CFRelease(pv);
            return None;
        }
    };
    let mut out = None;
    if CFGetTypeID(pv) == AXValueGetTypeID() && CFGetTypeID(sv) == AXValueGetTypeID() {
        let mut p = CGPointF { x: 0.0, y: 0.0 };
        let mut s = CGSizeF {
            width: 0.0,
            height: 0.0,
        };
        let r1 = AXValueGetValue(pv, 1, &mut p as *mut CGPointF as *mut c_void);
        let r2 = AXValueGetValue(sv, 2, &mut s as *mut CGSizeF as *mut c_void);
        if r1 != 0 && r2 != 0 {
            out = Some((p.x, p.y, s.width, s.height));
        }
    }
    CFRelease(pv);
    CFRelease(sv);
    out
}

fn short_role(role: &str) -> &'static str {
    match role {
        "AXButton" => "button",
        "AXTextField" | "AXSearchField" => "text field",
        "AXTextArea" => "text area",
        "AXStaticText" => "text",
        "AXMenuButton" => "menu button",
        "AXPopUpButton" => "popup",
        "AXCheckBox" => "checkbox",
        "AXRadioButton" => "radio",
        "AXTab" => "tab",
        "AXLink" => "link",
        "AXMenuItem" => "menu item",
        "AXImage" => "image",
        "AXSlider" => "slider",
        "AXComboBox" => "combo box",
        "AXRow" => "row",
        "AXCell" => "cell",
        "AXIncrementor" => "stepper",
        "AXColorWell" => "color",
        _ => "element",
    }
}

/// Topmost visible window of another app (skips Sidekick's own windows).
fn target_app() -> Option<(i32, String)> {
    let windows = copy_window_info(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
        kCGNullWindowID,
    )?;
    unsafe {
        let arr = windows.as_concrete_TypeRef() as *const c_void;
        let n = CFArrayGetCount(arr);
        let my_pid = std::process::id() as i32;
        let key_w = CFString::new("Width");
        let key_h = CFString::new("Height");
        for i in 0..n.min(200) {
            let d = CFArrayGetValueAtIndex(arr, i);
            if d.is_null() || CFGetTypeID(d) != CFDictionaryGetTypeID() {
                continue;
            }
            let pid = cf_num(CFDictionaryGetValue(d, kCGWindowOwnerPID as *const c_void))
                .unwrap_or(0.0) as i32;
            let owner = cf_str(CFDictionaryGetValue(d, kCGWindowOwnerName as *const c_void));
            if pid <= 0
                || pid == my_pid
                || owner == "Sidekick"
                || owner == "Window Server"
                || owner == "Dock"
                || owner == "Control Center"
                || owner == "Notification Center"
            {
                continue;
            }
            let layer =
                cf_num(CFDictionaryGetValue(d, kCGWindowLayer as *const c_void)).unwrap_or(0.0);
            if layer != 0.0 {
                continue;
            }
            let b = CFDictionaryGetValue(d, kCGWindowBounds as *const c_void);
            if b.is_null() || CFGetTypeID(b) != CFDictionaryGetTypeID() {
                continue;
            }
            let bw = cf_num(CFDictionaryGetValue(
                b,
                key_w.as_concrete_TypeRef() as *const c_void,
            ))
            .unwrap_or(0.0);
            let bh = cf_num(CFDictionaryGetValue(
                b,
                key_h.as_concrete_TypeRef() as *const c_void,
            ))
            .unwrap_or(0.0);
            if bw > 180.0 && bh > 140.0 {
                return Some((pid, owner));
            }
        }
    }
    None
}

/// Retained Accessibility root for the app's focused (or first) window.
unsafe fn app_root(pid: i32) -> *const c_void {
    let app_el = AXUIElementCreateApplication(pid);
    if app_el.is_null() {
        return std::ptr::null();
    }
    AXUIElementSetMessagingTimeout(app_el, 1.0);
    let mut root: *const c_void = std::ptr::null();
    if let Some(w) = copy_attr(app_el, "AXFocusedWindow") {
        root = w;
    }
    if root.is_null() {
        if let Some(wins) = copy_attr(app_el, "AXWindows") {
            if CFGetTypeID(wins) == CFArrayGetTypeID() && CFArrayGetCount(wins) > 0 {
                let first = CFArrayGetValueAtIndex(wins, 0);
                if !first.is_null() {
                    CFRetain(first);
                    root = first;
                }
            }
            CFRelease(wins);
        }
    }
    if root.is_null() {
        CFRetain(app_el);
        root = app_el;
    }
    CFRelease(app_el);
    root
}

/// True when the keyboard focus is already in a normal text-entry field.
/// Used before typing so Sidekick clicks a visible search/text field first
/// when focus is elsewhere. Secure password fields are never text targets.
pub fn focused_is_text_input() -> bool {
    if !accessibility_trusted() {
        return false;
    }
    unsafe {
        let sys = AXUIElementCreateSystemWide();
        if sys.is_null() {
            return false;
        }
        let attr = CFString::new("AXFocusedUIElement");
        let mut val: *const c_void = std::ptr::null();
        let err = AXUIElementCopyAttributeValue(
            sys,
            attr.as_concrete_TypeRef() as *const c_void,
            &mut val,
        );
        CFRelease(sys);
        if err != 0 || val.is_null() {
            return false;
        }
        let role = attr_str(val, "AXRole");
        CFRelease(val);
        matches!(
            role.as_str(),
            "AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox"
        )
    }
}

/// Compact Accessibility text for the frontmost non-Sidekick app.
/// Returns None when permission is missing or there is too little to act on.
pub fn context() -> Option<String> {
    if !accessibility_trusted() {
        return None;
    }
    let (pid, app_name) = target_app()?;
    let geom = screen_geom();
    let sw = geom.points_w.max(1.0);
    let sh = geom.points_h.max(1.0);
    unsafe {
        let root = app_root(pid);
        if root.is_null() {
            return None;
        }
        let win_title = clean(&clip(&attr_str(root, "AXTitle"), 70));

        let mut items: Vec<Item> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut queue: Vec<(*const c_void, usize)> = vec![(root, 0)];
        let mut head = 0usize;
        let mut visited = 0usize;
        while head < queue.len() {
            if items.len() >= 260 || visited >= 2600 {
                break;
            }
            let (el, depth) = queue[head];
            head += 1;
            visited += 1;
            if depth <= 18 {
                let role = attr_str(el, "AXRole");
                let subrole = attr_str(el, "AXSubrole");
                if role != "AXSecureTextField" && subrole != "AXSecureTextField" {
                    let mut label = clean(&attr_str(el, "AXTitle"));
                    if label.is_empty() {
                        label = clean(&attr_str(el, "AXDescription"));
                    }
                    if label.is_empty() {
                        label = clean(&attr_str(el, "AXPlaceholderValue"));
                    }
                    if label.is_empty() {
                        label = clean(&attr_str(el, "AXIdentifier"));
                    }
                    let mut value = clean(&attr_str(el, "AXValue"));
                    label = clip(&label, 90);
                    value = clip(&value, 90);
                    let is_input = matches!(
                        role.as_str(),
                        "AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox"
                    );
                    let is_text = role == "AXStaticText";
                    let interactive = matches!(
                        role.as_str(),
                        "AXButton"
                            | "AXMenuButton"
                            | "AXPopUpButton"
                            | "AXCheckBox"
                            | "AXRadioButton"
                            | "AXTab"
                            | "AXLink"
                            | "AXMenuItem"
                            | "AXSlider"
                            | "AXRow"
                            | "AXCell"
                            | "AXIncrementor"
                            | "AXColorWell"
                    );
                    let record = interactive
                        || is_input
                        || is_text
                        || (role == "AXImage" && !label.is_empty());
                    let has_content =
                        !label.is_empty() || ((is_input || is_text) && !value.is_empty());
                    if record && has_content {
                        if let Some((fx, fy, fw, fh)) = attr_frame(el) {
                            let cx = fx + fw / 2.0;
                            let cy = fy + fh / 2.0;
                            if fw >= 3.0
                                && fh >= 3.0
                                && cx >= 0.0
                                && cy >= 0.0
                                && cx <= sw
                                && cy <= sh
                                && !(fw > sw * 0.96 && fh > sh * 0.9)
                            {
                                let nx = ((cx / sw * 1000.0).round() as i64).clamp(0, 1000) as i32;
                                let ny = ((cy / sh * 1000.0).round() as i64).clamp(0, 1000) as i32;
                                let display = if label.is_empty() { value.clone() } else { label };
                                let extra = if value != display && !value.is_empty() {
                                    value
                                } else {
                                    String::new()
                                };
                                let key = format!("{role}|{display}|{extra}|{nx}|{ny}");
                                if seen.insert(key) {
                                    items.push(Item {
                                        role: short_role(&role).to_string(),
                                        label: display,
                                        value: extra,
                                        x: nx,
                                        y: ny,
                                    });
                                }
                            }
                        }
                    }
                }
                if depth < 18 {
                    if let Some(kids) = copy_attr(el, "AXChildren") {
                        if CFGetTypeID(kids) == CFArrayGetTypeID() {
                            let n = CFArrayGetCount(kids);
                            for i in 0..n.min(80) {
                                let k = CFArrayGetValueAtIndex(kids, i);
                                if !k.is_null() {
                                    CFRetain(k);
                                    queue.push((k, depth + 1));
                                }
                            }
                        }
                        CFRelease(kids);
                    }
                }
            }
            CFRelease(el);
        }
        for (el, _) in queue.iter().skip(head) {
            CFRelease(*el);
        }
        if items.len() < 3 {
            return None;
        }
        items.sort_by_key(|i| (i.y, i.x));
        let mut s = String::new();
        if !win_title.is_empty() {
            s.push_str(&format!("App: {app_name} — window \"{win_title}\"\n"));
        } else {
            s.push_str(&format!("App: {app_name}\n"));
        }
        s.push_str("Elements (role \"label\" center x,y normalized 0..1000):\n");
        for it in items.iter().take(140) {
            s.push_str(&format!(
                "- {} \"{}\" ({},{})",
                it.role, it.label, it.x, it.y
            ));
            if !it.value.is_empty() {
                s.push_str(&format!(" = \"{}\"", it.value));
            }
            s.push('\n');
        }
        Some(s)
    }
}

/// Centers (normalized 0..1000) of visible scrollable areas in the frontmost
/// non-Sidekick window, largest first. Empty when the window has no scroll area.
pub fn scroll_points() -> Vec<(f64, f64)> {
    if !accessibility_trusted() {
        return Vec::new();
    }
    let Some((pid, _)) = target_app() else {
        return Vec::new();
    };
    let geom = screen_geom();
    let sw = geom.points_w.max(1.0);
    let sh = geom.points_h.max(1.0);
    unsafe {
        let root = app_root(pid);
        if root.is_null() {
            return Vec::new();
        }
        let win_frame = attr_frame(root);
        let mut areas: Vec<(f64, (f64, f64, f64, f64))> = Vec::new();
        let mut found_bar = false;
        let mut queue: Vec<(*const c_void, usize)> = vec![(root, 0)];
        let mut head = 0usize;
        let mut visited = 0usize;
        while head < queue.len() {
            if visited >= 1600 {
                break;
            }
            let (el, depth) = queue[head];
            head += 1;
            visited += 1;
            if depth <= 18 {
                let role = attr_str(el, "AXRole");
                if role == "AXScrollArea" {
                    if let Some((fx, fy, fw, fh)) = attr_frame(el) {
                        let cx = fx + fw / 2.0;
                        let cy = fy + fh / 2.0;
                        let inside_win = win_frame
                            .map(|(wx, wy, ww, wh)| {
                                cx >= wx - 8.0
                                    && cx <= wx + ww + 8.0
                                    && cy >= wy - 8.0
                                    && cy <= wy + wh + 8.0
                            })
                            .unwrap_or(true);
                        if fw >= 50.0
                            && fh >= 40.0
                            && inside_win
                            && cx >= 0.0
                            && cy >= 0.0
                            && cx <= sw
                            && cy <= sh
                            && !(fw > sw * 0.96 && fh > sh * 0.9)
                        {
                            areas.push((fw * fh, (fx, fy, fw, fh)));
                        }
                    }
                } else if role == "AXScrollBar" {
                    found_bar = true;
                }
                if depth < 18 {
                    if let Some(kids) = copy_attr(el, "AXChildren") {
                        if CFGetTypeID(kids) == CFArrayGetTypeID() {
                            let n = CFArrayGetCount(kids);
                            for i in 0..n.min(80) {
                                let k = CFArrayGetValueAtIndex(kids, i);
                                if !k.is_null() {
                                    CFRetain(k);
                                    queue.push((k, depth + 1));
                                }
                            }
                        }
                        CFRelease(kids);
                    }
                }
            }
            CFRelease(el);
        }
        for (el, _) in queue.iter().skip(head) {
            CFRelease(*el);
        }
        areas.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut rects: Vec<(f64, f64, f64, f64)> = areas.into_iter().take(4).map(|(_, r)| r).collect();
        if rects.is_empty() {
            if let Some(fr) = win_frame {
                if found_bar {
                    rects.push(fr);
                }
            }
        }
        let mut points: Vec<(i64, i64)> = Vec::new();
        for (fx, fy, fw, fh) in rects {
            let nx = ((((fx + fw / 2.0) / sw) * 1000.0).clamp(0.0, 1000.0)).round() as i64;
            let ny = ((((fy + fh / 2.0) / sh) * 1000.0).clamp(0.0, 1000.0)).round() as i64;
            if !points.contains(&(nx, ny)) {
                points.push((nx, ny));
            }
        }
        points.into_iter().map(|(x, y)| (x as f64, y as f64)).collect()
    }
}
