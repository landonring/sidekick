// The agent loop: plan -> see -> decide -> risk gate -> act -> verify.
use crate::ax;
use crate::bridge;
use crate::capture;
use crate::engine;
use crate::input;
use crate::model::*;
use crate::risk;
use crate::skills;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};
use tokio::sync::oneshot;

enum Outcome {
    Done(String),
    Stopped,
    Failed(String),
}

fn is_cancelled(app: &AppHandle, ctl: &TaskHandle, task_id: &str) -> bool {
    if ctl.stop.load(Ordering::Relaxed) {
        return true;
    }
    let shared = app.state::<Shared>();
    let current = shared.current_task.lock().unwrap().clone();
    current.as_deref() != Some(task_id)
}

async fn wait_if_paused(ctl: &TaskHandle) {
    while ctl.pause.load(Ordering::Relaxed) && !ctl.stop.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

const CANCELLED: &str = "__sidekick_task_cancelled__";

/// Emit while the caller already holds `task_event_lock`.
fn emit_active_locked(app: &AppHandle, ctl: &TaskHandle, task_id: &str, mut payload: Value) {
    if is_cancelled(app, ctl, task_id) {
        return;
    }
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("task_id".into(), json!(task_id));
    }
    emit_task(app, payload);
}

/// Emit a task event only while this task is still the active one.
fn emit_active(app: &AppHandle, ctl: &TaskHandle, task_id: &str, payload: Value) {
    let shared = app.state::<Shared>();
    let _guard = shared.task_event_lock.lock().unwrap();
    emit_active_locked(app, ctl, task_id, payload);
}

async fn set_status(app: &AppHandle, ctl: &TaskHandle, task_id: &str, status: Status, msg: &str) {
    let shared = app.state::<Shared>();
    let _guard = shared.task_event_lock.lock().unwrap();
    if is_cancelled(app, ctl, task_id) {
        return;
    }
    shared.set_status(status, msg);
    emit_state(app, &shared);
    emit_active_locked(
        app,
        ctl,
        task_id,
        json!({"type": "status", "status": status, "message": msg}),
    );
}

/// Call the engine, but stop waiting as soon as the task is cancelled.
async fn request_task(
    app: &AppHandle,
    ctl: &TaskHandle,
    task_id: &str,
    method: reqwest::Method,
    path: &str,
    body: Value,
) -> Result<Value, String> {
    let shared = app.state::<Shared>();
    let fut = engine::engine_request(shared.inner(), method, path, Some(body));
    tokio::pin!(fut);
    loop {
        if is_cancelled(app, ctl, task_id) {
            return Err(CANCELLED.to_string());
        }
        tokio::select! {
            res = &mut fut => return res,
            _ = tokio::time::sleep(Duration::from_millis(80)) => {}
        }
    }
}

async fn wait_bool(
    app: &AppHandle,
    ctl: &TaskHandle,
    task_id: &str,
    mut rx: oneshot::Receiver<bool>,
) -> Option<bool> {
    // 10 minutes at 60 ms per tick.
    for _ in 0..10_000 {
        if is_cancelled(app, ctl, task_id) {
            return None;
        }
        match rx.try_recv() {
            Ok(v) => return Some(v),
            Err(oneshot::error::TryRecvError::Empty) => {
                tokio::time::sleep(Duration::from_millis(60)).await
            }
            Err(oneshot::error::TryRecvError::Closed) => return None,
        }
    }
    None
}

async fn wait_string(
    app: &AppHandle,
    ctl: &TaskHandle,
    task_id: &str,
    mut rx: oneshot::Receiver<String>,
) -> Option<String> {
    for _ in 0..10_000 {
        if is_cancelled(app, ctl, task_id) {
            return None;
        }
        match rx.try_recv() {
            Ok(v) => return Some(v),
            Err(oneshot::error::TryRecvError::Empty) => {
                tokio::time::sleep(Duration::from_millis(60)).await
            }
            Err(oneshot::error::TryRecvError::Closed) => return None,
        }
    }
    None
}

/// Forward a cloud key-fallback note (from `/plan`, `/act` or `/verify`) to the UI.
fn forward_note(app: &AppHandle, ctl: &TaskHandle, task_id: &str, value: &Value) {
    if let Some(note) = value.get("note").and_then(|v| v.as_str()) {
        let note = note.trim();
        if !note.is_empty() {
            emit_active(app, ctl, task_id, json!({"type": "note", "text": note}));
        }
    }
}

fn push_history(history: &mut Vec<Value>, action: &str, say: &str, result: &str) {
    history.push(json!({"action": action, "say": say, "result": result}));
    if history.len() > 10 {
        let n = history.len() - 10;
        history.drain(0..n);
    }
}

/// Wait until the named app is frontmost. Polls briefly instead of a fixed
/// long sleep so simple tasks finish as soon as the window is ready.
async fn wait_for_frontmost(expected: &str, timeout_ms: u64) -> bool {
    let want = expected.trim().to_lowercase();
    if want.is_empty() {
        return false;
    }
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        let front = risk::frontmost_app().to_lowercase();
        if !front.is_empty()
            && (front == want || front.contains(&want) || want.contains(&front))
        {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
}

/// True when the answer only says that the information is missing or tells the
/// user to use a control. Sidekick must act again instead of finishing.
fn answer_looks_incomplete(text: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r#"(?i)(not found:|does not show|doesn't show|does not display|doesn't display|screen does not|not visible|isn't visible|is not visible|no route|no information|no (?:driving|weather|forecast|traffic|route) information|could not find|couldn't find|cannot find|can't find|unable to find|does not contain|doesn't contain|use the [^.]{0,40}(?:button|tab|menu|option|link)|click (?:the )?[^.]{0,40}(?:button|tab|menu|option|link))"#)
            .expect("incomplete answer regex")
    });
    re.is_match(text.trim())
}

/// Pull the label of a typeable AX line: - text field "Search" (185,65) = ""
fn context_line_label(line: &str) -> String {
    let Some(rest) = line.trim().strip_prefix("- ") else {
        return String::new();
    };
    let Some(start) = rest.find('"') else {
        return String::new();
    };
    let after = &rest[start + 1..];
    match after.find('"') {
        Some(end) => after[..end].to_lowercase(),
        None => String::new(),
    }
}

/// Pick a text field center from an AX context list only when it matches the
/// step. A search step prefers a search field; another step needs its label
/// or the only visible field. This avoids clicking an unrelated toolbar box.
fn text_field_center(ctx: &str, step: &str) -> Option<(f64, f64)> {
    let step_low = step.to_lowercase();
    let prefer_search = step_low.contains("search") || step_low.contains("find");
    let step_words: Vec<&str> = step_low
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| w.len() >= 3)
        .collect();
    let mut fields: Vec<((f64, f64), String, String)> = Vec::new();
    for line in ctx.lines() {
        let t = line.trim();
        let Some(rest) = t.strip_prefix("- ") else {
            continue;
        };
        let typeable = rest.starts_with("text field ")
            || rest.starts_with("text area ")
            || rest.starts_with("combo box ");
        if !typeable {
            continue;
        }
        let Some(center) = context_line_center(t) else {
            continue;
        };
        fields.push((center, rest.to_lowercase(), context_line_label(t)));
    }
    if prefer_search {
        if let Some((center, _, _)) = fields
            .iter()
            .find(|(_, low, _)| low.contains("search") || low.contains("find"))
        {
            return Some(*center);
        }
        return if fields.len() == 1 {
            Some(fields[0].0)
        } else {
            None
        };
    }
    if let Some((center, _, _)) = fields.iter().find(|(_, _, label)| {
        !label.is_empty()
            && (step_low.contains(label.as_str())
                || label.contains(step_low.as_str())
                || step_words.iter().any(|w| {
                    w.len() >= 3 && (label.contains(*w) || w.contains(label.as_str()))
                }))
    }) {
        return Some(*center);
    }
    None
}

fn context_line_center(line: &str) -> Option<(f64, f64)> {
    // Parse only the element part before " = value" so a value ending in ")"
    // cannot hide the coordinates.
    let head = line.split_once(" = ").map(|(h, _)| h).unwrap_or(line);
    let close = head.rfind(')')?;
    let open = head[..close].rfind(" (")?;
    let inside = &head[open + 2..close];
    let (x, y) = inside.split_once(',')?;
    Some((x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?))
}

fn normalize_context_line(line: &str) -> String {
    static COORD_RE: OnceLock<Regex> = OnceLock::new();
    let re = COORD_RE.get_or_init(|| {
        Regex::new(r" \(\d{1,4},\s*\d{1,4}\)").expect("coordinate regex")
    });
    re.replace_all(line.trim(), "").trim().to_string()
}

fn context_line_set(ctx: &str) -> HashSet<String> {
    ctx.lines()
        .map(str::trim)
        .filter(|l| l.starts_with("- "))
        .map(normalize_context_line)
        .collect()
}

/// Text-mode step verification: real UI changes add or replace elements. A
/// pure pixel change (for example panning a map) does not count as progress.
fn screen_changed_by_ax(before: &str, after: &str) -> bool {
    if before.trim().is_empty() || after.trim().is_empty() {
        return false;
    }
    let a = context_line_set(before);
    let b = context_line_set(after);
    let added = b.difference(&a).count();
    let removed = a.difference(&b).count();
    added >= 2 || (added >= 1 && removed >= 1)
}

fn emit_annotation_for(app: &AppHandle, action: &Value, note: &str) -> Value {
    let ann = action
        .get("annotation")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let field = |key: &str, default: f64| -> f64 {
        ann.get(key)
            .and_then(|v| v.as_f64())
            .or_else(|| action.get(key).and_then(|v| v.as_f64()))
            .unwrap_or(default)
    };
    let mut kind = ann
        .get("kind")
        .and_then(|v| v.as_str())
        .unwrap_or("label")
        .to_string();
    if !["box", "circle", "arrow", "label"].contains(&kind.as_str()) {
        kind = "label".into();
    }
    let mut text = ann
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if text.is_empty() {
        text = action
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
    }
    if text.is_empty() {
        text = note.to_string();
    }
    let x = field("x", 500.0);
    let y = field("y", 500.0);
    let x2 = field("x2", (x + 140.0).min(1000.0));
    let y2 = field("y2", (y + 70.0).min(1000.0));
    let id = format!("a-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    let payload = json!({
        "id": id,
        "kind": kind,
        "x": x, "y": y, "x2": x2, "y2": y2,
        "text": text,
        "color": "accent",
        "ttl_ms": 9000,
    });
    emit_annotation(app, payload.clone());
    payload
}

/// If a step is simply "Open the Weather app", launch it directly with `open -a`.
/// This skips a full vision round-trip for the most common first step.
fn fast_open_app(step_title: &str) -> Option<String> {
    let raw = step_title.trim();
    let lower = raw.to_lowercase();
    let mut rest = "";
    for prefix in ["open ", "launch ", "start "] {
        if lower.starts_with(prefix) {
            rest = raw[prefix.len()..].trim();
            break;
        }
    }
    if rest.is_empty() {
        return None;
    }
    let first = rest.split(" and ").next().unwrap_or(rest).trim();
    let mut name = first
        .trim_end_matches(|c: char| c == '.' || c == '!' || c == ',')
        .trim();
    let low = name.to_lowercase();
    for art in ["the ", "a ", "an "] {
        if low.starts_with(art) {
            name = name[art.len()..].trim();
            break;
        }
    }
    let mut lname = name.to_lowercase();
    for suf in [" application", " app"] {
        if lname.ends_with(suf) {
            name = name[..name.len() - suf.len()].trim();
            lname = name.to_lowercase();
        }
    }
    if name.is_empty() || name.len() > 32 {
        return None;
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '&' | '\''))
    {
        return None;
    }
    let bad = [
        "new", "file", "folder", "tab", "window", "menu", "search", "url", "page",
        "site", "link", "document", "email", "message", "the", "driving", "directions",
        "route",
    ];
    let words: Vec<&str> = lname.split_whitespace().collect();
    if words.is_empty() || words.iter().any(|w| bad.contains(w)) {
        return None;
    }
    Some(name.to_string())
}

/// Steps that ask for an answer from what is already on screen.
fn is_read_step(title: &str) -> bool {
    let low = title.trim().to_lowercase();
    let first = low
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches(|c: char| !c.is_ascii_alphabetic());
    matches!(
        first,
        "check" | "read" | "find" | "see" | "look" | "report" | "tell" | "determine"
            | "confirm" | "verify" | "summarize" | "summarise" | "review" | "answer" | "explain"
            | "show" | "list" | "give" | "what" | "what's" | "what’s" | "whats" | "how"
            | "who" | "where" | "when" | "which" | "why" | "is" | "are" | "do" | "does"
            | "did" | "can" | "could" | "should" | "will" | "would" | "has" | "have"
    )
}

/// How long the blue Sidekick cursor should glide from the last point to the
/// next one. Longer moves take a little longer, with a cap so tasks stay fast.
fn cursor_travel_ms(from: (f64, f64), to: (f64, f64)) -> u64 {
    let geom = input::geom();
    let dx = (to.0 - from.0) / 1000.0 * geom.points_w;
    let dy = (to.1 - from.1) / 1000.0 * geom.points_h;
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < 3.0 {
        140
    } else {
        (260.0 + dist * 0.55).clamp(300.0, 720.0).round() as u64
    }
}

/// Show Sidekick's own cursor and glide it to where the next action will
/// happen. Returns the travel time in ms so the click can wait for arrival.
fn emit_cursor_for(
    app: &AppHandle,
    action: &Value,
    kind: &str,
    last: &mut Option<(f64, f64)>,
) -> u64 {
    let num_in = |obj: &Value, key: &str| -> Option<f64> {
        obj.get(key)
            .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok())))
    };
    let xy = match kind {
        "click" | "double_click" | "right_click" | "drag" | "scroll" => Some((
            num_in(action, "x").unwrap_or(500.0).clamp(0.0, 1000.0),
            num_in(action, "y").unwrap_or(500.0).clamp(0.0, 1000.0),
        )),
        "annotate" => {
            let ann = action.get("annotation").filter(|v| v.is_object());
            let field = |k: &str, d: f64| -> f64 {
                ann.and_then(|a| num_in(a, k))
                    .or_else(|| num_in(action, k))
                    .unwrap_or(d)
                    .clamp(0.0, 1000.0)
            };
            Some((field("x", 500.0), field("y", 500.0)))
        }
        "type" | "key" | "hotkey" => *last,
        _ => None,
    };
    let Some((x, y)) = xy else {
        return 0;
    };
    let typed = matches!(kind, "type" | "key" | "hotkey");
    let from = if typed {
        None
    } else {
        last.or_else(|| input::pointer_norm(&input::geom()))
    };
    let travel = if typed {
        0
    } else {
        from.map(|f| cursor_travel_ms(f, (x, y))).unwrap_or(0)
    };
    *last = Some((x, y));
    let mut payload = json!({
        "id": format!("c-{}", &uuid::Uuid::new_v4().to_string()[..8]),
        "x": x,
        "y": y,
        "kind": kind,
        "ttl_ms": 15000,
        "travel_ms": travel,
    });
    if let Some((fx, fy)) = from {
        payload["from_x"] = json!(fx);
        payload["from_y"] = json!(fy);
    }
    if kind == "drag" {
        payload["x2"] = json!(num_in(action, "x2").unwrap_or(x).clamp(0.0, 1000.0));
        payload["y2"] = json!(num_in(action, "y2").unwrap_or(y).clamp(0.0, 1000.0));
    } else if kind == "annotate" {
        let ann = action.get("annotation").filter(|v| v.is_object());
        let field = |k: &str, d: f64| -> f64 {
            ann.and_then(|a| num_in(a, k))
                .or_else(|| num_in(action, k))
                .unwrap_or(d)
                .clamp(0.0, 1000.0)
        };
        payload["x2"] = json!(field("x2", x));
        payload["y2"] = json!(field("y2", y));
    }
    emit_cursor(app, payload);
    travel
}

/// Identity of an element line without its trailing "(x,y)" center, so the
/// same row keeps one entry when it moves during scrolling.
fn context_line_key(line: &str) -> &str {
    let t = line.trim();
    match t.rfind(" (") {
        Some(i) if t.ends_with(')') => &t[..i],
        _ => t,
    }
}

/// Add element lines that were not in an earlier screen snapshot to the
/// combined context. Returns how many new lines were added.
fn append_new_lines(combined: &mut String, seen: &mut HashSet<String>, next: &str) -> usize {
    let mut added = String::new();
    let mut count = 0usize;
    for line in next.lines() {
        let t = line.trim();
        if !t.starts_with("- ") {
            continue;
        }
        if seen.insert(context_line_key(t).to_string()) {
            added.push_str(t);
            added.push('\n');
            count += 1;
        }
    }
    if count > 0 {
        combined.push_str("\nElement list after scrolling down (more rows):\n");
        combined.push_str(&added);
    }
    count
}

/// Read the frontmost window as Accessibility text. If the window has a
/// scrollable area, scroll down through it and add elements that were not
/// visible at first (for example lower rows of a forecast or a long list), so
/// the answer step does not miss content below the fold.
async fn read_all_screen_context(
    app: &AppHandle,
    ctl: &TaskHandle,
    task_id: &str,
) -> Option<String> {
    let first = ax::context()?;
    if is_cancelled(app, ctl, task_id) {
        return None;
    }
    let points = ax::scroll_points();
    if points.is_empty() {
        return Some(first);
    }
    let geom = capture::screen_geom();
    let mut combined = first.clone();
    let mut seen: HashSet<String> = first
        .lines()
        .map(context_line_key)
        .filter(|l| l.starts_with("- "))
        .map(|l| l.to_string())
        .collect();
    let mut tried: HashSet<(i64, i64)> = HashSet::new();
    let mut active: Option<(f64, f64)> = None;
    let mut active_scrolls = 0u32;
    let mut attempts = 0u32;
    while attempts < 5 {
        let point = match active {
            Some(p) => p,
            None => {
                let next = points
                    .iter()
                    .find(|(x, y)| !tried.contains(&(*x as i64, *y as i64)));
                match next {
                    Some(&p) => p,
                    None => break,
                }
            }
        };
        attempts += 1;
        if is_cancelled(app, ctl, task_id) {
            return None;
        }
        let scroll = json!({
            "action": "scroll",
            "direction": "down",
            "amount": 10,
            "x": point.0,
            "y": point.1,
        });
        let scrolled = {
            let _hidden = input::HiddenCursor::hide();
            input::execute_action(&scroll, &geom)
        };
        if scrolled.is_err() {
            tried.insert((point.0 as i64, point.1 as i64));
            active = None;
            continue;
        }
        tokio::time::sleep(Duration::from_millis(420)).await;
        if is_cancelled(app, ctl, task_id) {
            return None;
        }
        let next = ax::context();
        let added = match next.as_deref() {
            Some(text) => append_new_lines(&mut combined, &mut seen, text),
            None => 0,
        };
        if added == 0 {
            // Nothing new: undo the scroll so the app stays where it was, then
            // try another scroll area if one exists.
            let undo = json!({
                "action": "scroll",
                "direction": "up",
                "amount": 10,
                "x": point.0,
                "y": point.1,
            });
            let _hidden = input::HiddenCursor::hide();
            let _ = input::execute_action(&undo, &geom);
            tried.insert((point.0 as i64, point.1 as i64));
            active = None;
            active_scrolls = 0;
            continue;
        }
        if active.is_none() {
            active = Some(point);
            active_scrolls = 0;
        }
        active_scrolls += 1;
        if active_scrolls >= 3 || combined.len() >= 15_000 {
            tried.insert((point.0 as i64, point.1 as i64));
            active = None;
            active_scrolls = 0;
        }
    }
    Some(combined)
}

/// Entry point: runs one task and always leaves the app in a clean state.
pub async fn run_task(
    app: AppHandle,
    goal: String,
    mode: String,
    task_id: String,
    ctl: TaskHandle,
) {
    let result = run_inner(&app, &goal, &mode, &task_id, &ctl).await;
    let shared = app.state::<Shared>();
    let _guard = shared.task_event_lock.lock().unwrap();
    let is_current = shared.current_task.lock().unwrap().as_deref() == Some(task_id.as_str());
    if is_current {
        *shared.task.lock().unwrap() = None;
        *shared.current_task.lock().unwrap() = None;
        *shared.active_step.lock().unwrap() = None;
        clear_annotations(&app);
        shared.set_status(Status::Idle, "");
        emit_state(&app, &shared);
        match result {
            Ok(Outcome::Done(summary)) => emit_task(
                &app,
                json!({"type": "done", "task_id": task_id, "ok": true, "summary": summary}),
            ),
            Ok(Outcome::Stopped) => emit_task(
                &app,
                json!({"type": "done", "task_id": task_id, "ok": false, "summary": "Stopped."}),
            ),
            Ok(Outcome::Failed(message)) => emit_task(
                &app,
                json!({"type": "done", "task_id": task_id, "ok": false, "summary": message}),
            ),
            Err(message) => {
                emit_task(
                    &app,
                    json!({"type": "error", "message": message, "task_id": task_id}),
                );
                emit_task(
                    &app,
                    json!({"type": "done", "task_id": task_id, "ok": false, "summary": message}),
                );
            }
        }
    }
}

async fn run_inner(
    app: &AppHandle,
    goal: &str,
    mode: &str,
    task_id: &str,
    ctl: &TaskHandle,
) -> Result<Outcome, String> {
    let teach = mode == "teach";

    set_status(app, ctl, task_id, Status::Running, "Planning the task").await;
    clear_annotations(app);

    // ---------- Plan ----------
    let mut steps: Vec<(u32, String)> = Vec::new();
    let mut plan_summary = String::new();
    // Fast skills skip the slow planner model for the most common goals.
    let maps_skill = if teach { None } else { skills::maps_route(goal) };
    if let Some(route) = &maps_skill {
        steps.push((
            1,
            format!("Open driving directions to {} in Apple Maps", route.to),
        ));
        steps.push((2, "Read the driving time".to_string()));
        plan_summary = match route.from.as_deref() {
            Some(from) => format!("Open Apple Maps driving directions from {from} to {}.", route.to),
            None => format!("Open Apple Maps driving directions from here to {}.", route.to),
        };
    } else if !teach {
        if let Some(app_name) = skills::simple_open_goal(goal) {
            steps.push((1, format!("Open {app_name}")));
            plan_summary = format!("Open {app_name}.");
        }
    }
    if steps.is_empty() {
        let plan = match request_task(
            app,
            ctl,
            task_id,
            reqwest::Method::POST,
            "/plan",
            json!({"goal": goal, "history": []}),
        )
        .await
        {
            Ok(v) => v,
            Err(e) => {
                if is_cancelled(app, ctl, task_id) {
                    return Ok(Outcome::Stopped);
                }
                return Err(e);
            }
        };
        if is_cancelled(app, ctl, task_id) {
            return Ok(Outcome::Stopped);
        }
        forward_note(app, ctl, task_id, &plan);
        if let Some(arr) = plan.get("steps").and_then(|a| a.as_array()) {
            for (i, st) in arr.iter().enumerate() {
                let title = st
                    .get("title")
                    .and_then(|t| t.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if title.is_empty() {
                    continue;
                }
                let id = st
                    .get("id")
                    .and_then(|x| x.as_u64())
                    .unwrap_or((i + 1) as u64) as u32;
                steps.push((id, title));
            }
        }
        if steps.is_empty() {
            steps.push((1, goal.to_string()));
        }
        if let Some(s) = plan.get("summary").and_then(|s| s.as_str()) {
            plan_summary = s.to_string();
        }
    }
    if plan_summary.is_empty() {
        plan_summary = steps
            .iter()
            .map(|(_, t)| t.clone())
            .collect::<Vec<_>>()
            .join(" → ");
    }
    let plan_steps: Vec<Value> = steps
        .iter()
        .map(|(id, t)| json!({"id": id, "title": t, "status": "pending"}))
        .collect();
    emit_active(
        app,
        ctl,
        task_id,
        json!({"type": "plan", "task_id": task_id, "summary": plan_summary, "steps": plan_steps}),
    );

    let mut history: Vec<Value> = Vec::new();
    let mut maps_context: Option<String> = None;
    let mut last_cursor: Option<(f64, f64)> = None;
    let mut last_click: Option<(String, f64, f64)> = None;
    let mut actions_used: u32 = 0;
    let mut outcome = Outcome::Done("All steps finished.".into());
    let mut stop_loop = false;

    'outer: for (si, (step_id, step_title)) in steps.iter().enumerate() {
        if is_cancelled(app, ctl, task_id) {
            return Ok(Outcome::Stopped);
        }
                wait_if_paused(ctl).await;
        if is_cancelled(app, ctl, task_id) {
            return Ok(Outcome::Stopped);
        }
        let step_id = *step_id;

        set_status(
            app,
            ctl,
            task_id,
            Status::Running,
            &format!("Step {}/{}: {}", si + 1, steps.len(), step_title),
        )
        .await;
        emit_active(
            app,
            ctl,
            task_id,
            json!({"type": "step", "step_id": step_id, "title": step_title, "status": "active"}),
        );

        // Apple Maps driving directions fast path: open the route directly and
        // read the time, with no model call when the route card is visible.
        if let Some(route) = maps_skill.as_ref() {
            if si == 0 && !teach {
                let settings = {
                    let shared = app.state::<Shared>();
                    let s = shared.settings.lock().unwrap().clone();
                    s
                };
                let say = skills::route_say(route);
                let probe = json!({"action": "open_app", "app": "Maps", "say": say});
                let front = risk::frontmost_app();
                let reasons = risk::check(&probe, goal, &settings, &front);
                let needs_ok = match settings.confirm_mode.as_str() {
                    "all" => true,
                    "never" => false,
                    _ => !reasons.is_empty(),
                };
                let blocked = risk::in_blocklist("Maps", &settings)
                    || risk::in_blocklist("Apple Maps", &settings);
                if !blocked && !needs_ok {
                    let url = skills::maps_url(route);
                    let url_arg = url.clone();
                    let opened = tokio::task::spawn_blocking(move || {
                        input::open_url_in_app("Maps", &url_arg)
                    })
                    .await;
                    if let Ok(Ok(())) = opened {
                        emit_active(
                            app,
                            ctl,
                            task_id,
                            json!({"type": "action", "step_id": step_id,
                                   "action": {"action": "open_app", "app": "Maps", "say": say},
                                   "say": say}),
                        );
                        let mut found_ctx: Option<String> = None;
                        let mut found_summary = None;
                        let deadline = Instant::now() + Duration::from_millis(9000);
                        loop {
                            if is_cancelled(app, ctl, task_id) {
                                return Ok(Outcome::Stopped);
                            }
                            if let Some(ctx) = ax::context() {
                                let is_maps = ctx
                                    .lines()
                                    .next()
                                    .map(|l| l.starts_with("App: Maps"))
                                    .unwrap_or(false);
                                if is_maps {
                                    if let Some(summary) = skills::extract_route_summary(&ctx) {
                                        found_summary = Some(summary);
                                        found_ctx = Some(ctx);
                                        break;
                                    }
                                    if found_ctx.is_none() {
                                        found_ctx = Some(ctx);
                                    }
                                }
                            }
                            if Instant::now() >= deadline {
                                break;
                            }
                            tokio::time::sleep(Duration::from_millis(280)).await;
                        }
                        maps_context = found_ctx;
                        let detail = match &found_summary {
                            Some((duration, dist)) => match dist.as_deref() {
                                Some(d) => format!("Opened Apple Maps directions ({duration}, {d})."),
                                None => format!("Opened Apple Maps directions ({duration})."),
                            },
                            None => "Opened Apple Maps directions.".to_string(),
                        };
                        emit_active(
                            app,
                            ctl,
                            task_id,
                            json!({"type": "result", "step_id": step_id, "ok": true, "detail": detail}),
                        );
                        push_history(
                            &mut history,
                            "open_app",
                            &say,
                            &format!("ok: opened Apple Maps directions to {}", route.to),
                        );
                        emit_active(
                            app,
                            ctl,
                            task_id,
                            json!({"type": "step", "step_id": step_id, "title": step_title, "status": "done"}),
                        );
                        continue 'outer;
                    }
                    emit_active(
                        app,
                        ctl,
                        task_id,
                        json!({"type": "result", "step_id": step_id, "ok": false,
                               "detail": "Could not open Apple Maps directions directly. Trying another way."}),
                    );
                    push_history(
                        &mut history,
                        "open_app",
                        &say,
                        "fail: could not open Apple Maps directions",
                    );
                }
            } else if si == 1 && !teach {
                if let Some(ctx) = maps_context.as_deref() {
                    if let Some((duration, distance)) = skills::extract_route_summary(ctx) {
                        let answer = skills::route_answer(route, &duration, distance.as_deref());
                        let detail = match distance.as_deref() {
                            Some(d) => format!("Driving time: {duration}, {d}"),
                            None => format!("Driving time: {duration}"),
                        };
                        set_status(app, ctl, task_id, Status::Running, "Reading the driving time").await;
                        emit_active(
                            app,
                            ctl,
                            task_id,
                            json!({"type": "result", "step_id": step_id, "ok": true, "detail": detail}),
                        );
                        emit_active(
                            app,
                            ctl,
                            task_id,
                            json!({"type": "step", "step_id": step_id, "title": step_title, "status": "done"}),
                        );
                        outcome = Outcome::Done(answer);
                        stop_loop = true;
                        break 'outer;
                    }
                }
            }
        }

        if !teach {
            if let Some(app_name) = fast_open_app(step_title) {
                let settings = {
                    let shared = app.state::<Shared>();
                    let s = shared.settings.lock().unwrap().clone();
                    s
                };
                let probe = json!({"action": "open_app", "app": app_name, "say": format!("Opening {app_name}.")});
                let front = risk::frontmost_app();
                let reasons = risk::check(&probe, goal, &settings, &front);
                let needs_ok = match settings.confirm_mode.as_str() {
                    "all" => true,
                    "never" => false,
                    _ => !reasons.is_empty(),
                };
                let canonical = input::canonical_app_name(&app_name);
                let blocked = risk::in_blocklist(&app_name, &settings)
                    || risk::in_blocklist(&canonical, &settings);
                let app_arg = app_name.clone();
                let canonical_arg = canonical.clone();
                let opened = if blocked || needs_ok {
                    false
                } else {
                    tokio::task::spawn_blocking(move || input::open_app(&app_arg).is_ok())
                        .await
                        .unwrap_or(false)
                };
                if opened {
                    let say = format!("Opening {app_name}.");
                    emit_active(
                        app,
                        ctl,
                        task_id,
                        json!({"type": "action", "step_id": step_id,
                               "action": {"action": "open_app", "app": app_name, "say": say},
                               "say": say}),
                    );
                    emit_active(
                        app,
                        ctl,
                        task_id,
                        json!({"type": "result", "step_id": step_id, "ok": true,
                               "detail": format!("Opened {app_name}.")}),
                    );
                    push_history(&mut history, "open_app", &say, &format!("ok: opened {app_name}"));
                    // Poll for the window instead of a fixed long sleep.
                    wait_for_frontmost(&canonical_arg, 2200).await;
                    tokio::time::sleep(Duration::from_millis(120)).await;
                    if is_cancelled(app, ctl, task_id) {
                        return Ok(Outcome::Stopped);
                    }
                    emit_active(
                        app,
                        ctl,
                        task_id,
                        json!({"type": "step", "step_id": step_id, "title": step_title, "status": "done"}),
                    );
                    if si + 1 == steps.len() {
                        outcome = Outcome::Done(format!("Opened {app_name}."));
                        stop_loop = true;
                        break 'outer;
                    }
                    continue 'outer;
                }
            }
        }

        // Last step asks for an answer: read it from the screen text directly.
        if !teach && si + 1 == steps.len() && is_read_step(step_title) && cfg!(target_arch = "x86_64") {
            let local = {
                let shared = app.state::<Shared>();
                let is_local = shared.settings.lock().unwrap().model_mode == "local";
                is_local
            };
            if local {
                let ctx = read_all_screen_context(app, ctl, task_id).await;
                if is_cancelled(app, ctl, task_id) {
                    return Ok(Outcome::Stopped);
                }
                if let Some(ctx) = ctx {
                    set_status(app, ctl, task_id, Status::Running, "Reading the screen").await;
                    match request_task(
                        app,
                        ctl,
                        task_id,
                        reqwest::Method::POST,
                        "/answer",
                        json!({"goal": goal, "ui_text": ctx, "history": history}),
                    )
                    .await
                    {
                        Ok(v) => {
                            if is_cancelled(app, ctl, task_id) {
                                return Ok(Outcome::Stopped);
                            }
                            forward_note(app, ctl, task_id, &v);
                            let answer = v
                                .get("answer")
                                .and_then(|x| x.as_str())
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            if !answer.is_empty() {
                                if answer_looks_incomplete(&answer) {
                                    // The screen does not show the answer yet. Do not
                                    // finish: fall into the action loop and use the
                                    // visible control (for example Directions).
                                    emit_active(
                                        app,
                                        ctl,
                                        task_id,
                                        json!({"type": "result", "step_id": step_id, "ok": false,
                                               "detail": "The answer is not on screen yet. Trying the next control."}),
                                    );
                                    push_history(
                                        &mut history,
                                        "answer_attempt",
                                        &answer,
                                        "incomplete: the screen did not show the answer; click a visible control that reveals it and do not return done until the answer is visible",
                                    );
                                } else {
                                    outcome = Outcome::Done(answer);
                                    emit_active(
                                        app,
                                        ctl,
                                        task_id,
                                        json!({"type": "step", "step_id": step_id, "title": step_title, "status": "done"}),
                                    );
                                    stop_loop = true;
                                    break 'outer;
                                }
                            }
                        }
                        Err(_) => {
                            if is_cancelled(app, ctl, task_id) {
                                return Ok(Outcome::Stopped);
                            }
                        }
                    }
                }
            }
        }

        let text_step_mode = !teach && cfg!(target_arch = "x86_64") && {
            let shared = app.state::<Shared>();
            let is_local = shared.settings.lock().unwrap().model_mode == "local";
            is_local
        };
        let mut per_step: u32 = 0;
        // Local text mode is much faster per step; cap retries so one bad click
        // cannot keep a task busy for minutes.
        let max_iters: u32 = if teach {
            4
        } else if text_step_mode {
            4
        } else {
            8
        };
        let mut step_done = false;
        let mut repeat_skips = 0u32;

        while per_step < max_iters {
            per_step += 1;
            if is_cancelled(app, ctl, task_id) {
                return Ok(Outcome::Stopped);
            }
            wait_if_paused(ctl).await;
            if is_cancelled(app, ctl, task_id) {
                return Ok(Outcome::Stopped);
            }

            let max_allowed = {
                let shared = app.state::<Shared>();
                let n = shared.settings.lock().unwrap().max_steps.clamp(1, 100);
                n
            };
            if actions_used >= max_allowed {
                outcome =
                    Outcome::Failed(format!("Stopped after {max_allowed} actions (step limit)."));
                stop_loop = true;
                break;
            }

            // ---------- See ----------
            let shot = match capture::capture_screen() {
                Ok(s) => s,
                Err(e) => {
                    emit_active(
                        app,
                        ctl,
                        task_id,
                        json!({"type": "result", "step_id": step_id, "ok": false, "detail": e}),
                    );
                    return Ok(Outcome::Failed(e));
                }
            };
            if is_cancelled(app, ctl, task_id) {
                return Ok(Outcome::Stopped);
            }
            set_status(app, ctl, task_id, Status::Running, "Looking at the screen").await;

            // ---------- Decide ----------
            // On Intel Macs a local vision pass takes ~35 s. Read the frontmost
            // app through Accessibility as text instead and send no image.
            let ui_text = if text_step_mode {
                if maps_skill.is_some() && si == 1 {
                    maps_context.clone().or_else(ax::context)
                } else {
                    ax::context()
                }
            } else {
                None
            };
            let plan_titles: Vec<String> = steps.iter().map(|(_, t)| t.clone()).collect();
            let mut act_body = json!({
                "goal": goal,
                "step": step_title,
                "mode": if teach { "teach" } else { "act" },
                "plan": plan_titles,
                "step_index": si,
                "screen": {"w": shot.width, "h": shot.height},
                "history": history,
                "last_annotation": Value::Null,
            });
            if let Some(ctx) = ui_text.as_deref() {
                act_body["ui_text"] = json!(ctx);
                act_body["screenshot_b64"] = json!("");
                act_body["screenshot_mime"] = json!("image/png");
            } else {
                act_body["screenshot_b64"] = json!(shot.b64.clone());
                act_body["screenshot_mime"] = json!("image/png");
            }
            let action = match request_task(
                app,
                ctl,
                task_id,
                reqwest::Method::POST,
                "/act",
                act_body,
            )
            .await
            {
                Ok(v) => {
                    if is_cancelled(app, ctl, task_id) {
                        return Ok(Outcome::Stopped);
                    }
                    forward_note(app, ctl, task_id, &v);
                    if v.is_object() {
                        v
                    } else {
                        json!({"action": "ask", "text": "I could not decide the next step. What should I do?"})
                    }
                }
                Err(e) => {
                    if is_cancelled(app, ctl, task_id) {
                        return Ok(Outcome::Stopped);
                    }
                    return Err(e);
                }
            };
            let kind = action
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("ask")
                .to_lowercase();
            let note = action
                .get("say")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            emit_active(
                app,
                ctl,
                task_id,
                json!({"type": "action", "step_id": step_id, "action": action, "say": note}),
            );

            match kind.as_str() {
                "done" => {
                    let summary = if note.is_empty() {
                        "Done.".to_string()
                    } else {
                        note.clone()
                    };
                    if !teach && answer_looks_incomplete(&summary) {
                        // The model tried to finish with a "not found" answer.
                        // Keep working while tries remain; never accept it as done.
                        emit_active(
                            app,
                            ctl,
                            task_id,
                            json!({"type": "result", "step_id": step_id, "ok": false,
                                   "detail": "Not finished yet. Using the screen to get the answer."}),
                        );
                        push_history(
                            &mut history,
                            "done",
                            &summary,
                            "incomplete: do not stop; click the visible control (for example Directions or Search) and keep going until the answer is on screen",
                        );
                        if per_step < max_iters {
                            continue;
                        }
                        // Out of tries: leave step_done false so the task ends
                        // with an honest failure, not a false success.
                        break;
                    }
                    outcome = Outcome::Done(summary);
                    step_done = true;
                    stop_loop = true;
                    break;
                }
                "next_step" => {
                    // The model says the current step is already done on screen.
                    let last_step = si + 1 >= steps.len();
                    let summary = if note.is_empty() {
                        "Done.".to_string()
                    } else {
                        note.clone()
                    };
                    if last_step && !teach && answer_looks_incomplete(&summary) {
                        emit_active(
                            app,
                            ctl,
                            task_id,
                            json!({"type": "result", "step_id": step_id, "ok": false,
                                   "detail": "Not finished yet. Using the screen to get the answer."}),
                        );
                        push_history(
                            &mut history,
                            "answer_attempt",
                            &summary,
                            "incomplete: the screen did not show the answer; click a visible control that reveals it",
                        );
                        if per_step < max_iters {
                            continue;
                        }
                        break;
                    }
                    push_history(&mut history, "next_step", &note, "ok: step already done");
                    emit_active(
                        app,
                        ctl,
                        task_id,
                        json!({"type": "result", "step_id": step_id, "ok": true,
                               "detail": "Step already done. Moving to the next step."}),
                    );
                    if last_step {
                        outcome = Outcome::Done(summary);
                        stop_loop = true;
                    }
                    step_done = true;
                    break;
                }
                "ask" => {
                    let question = action
                        .get("text")
                        .and_then(|v| v.as_str())
                        .filter(|t| !t.trim().is_empty())
                        .or_else(|| action.get("question").and_then(|v| v.as_str()))
                        .unwrap_or("How should I continue?")
                        .to_string();
                    let id = uuid::Uuid::new_v4().to_string();
                    let (tx, rx) = oneshot::channel::<String>();
                    {
                        let shared = app.state::<Shared>();
                        shared.answers.lock().unwrap().insert(id.clone(), tx);
                    }
                    set_status(
                        app,
                        ctl,
                        task_id,
                        Status::WaitingAnswer,
                        "Waiting for your answer",
                    )
                    .await;
                    emit_active(
                        app,
                        ctl,
                        task_id,
                        json!({"type": "question", "id": id, "question": question, "goal": goal}),
                    );
                    let answer = wait_string(app, ctl, task_id, rx).await;
                    let answer = match answer {
                        Some(a) => {
                            if is_cancelled(app, ctl, task_id) {
                                {
                                    let shared = app.state::<Shared>();
                                    shared.answers.lock().unwrap().remove(&id);
                                }
                                return Ok(Outcome::Stopped);
                            }
                            a
                        }
                        None => {
                            {
                                let shared = app.state::<Shared>();
                                shared.answers.lock().unwrap().remove(&id);
                            }
                            if is_cancelled(app, ctl, task_id) {
                                return Ok(Outcome::Stopped);
                            }
                            return Ok(Outcome::Failed("The question was dismissed.".into()));
                        }
                    };
                    let short: String = answer.chars().take(200).collect();
                    push_history(
                        &mut history,
                        "ask",
                        &format!("{question} -> {short}"),
                        "ok",
                    );
                    set_status(app, ctl, task_id, Status::Running, "Continuing").await;
                    continue;
                }
                "annotate" => {
                    let travel = emit_cursor_for(app, &action, "annotate", &mut last_cursor);
                    emit_annotation_for(app, &action, &note);
                    push_history(&mut history, "annotate", &note, "ok");
                    tokio::time::sleep(Duration::from_millis(travel.max(1200))).await;
                    continue;
                }
                _ if teach => {
                    emit_active(
                        app,
                        ctl,
                        task_id,
                        json!({"type": "result", "step_id": step_id, "ok": false,
                               "detail": "Teach mode only marks the screen. The action was not run."}),
                    );
                    push_history(&mut history, &kind, &note, "blocked: teach mode");
                    continue;
                }
                "browser" => {
                    let command = action
                        .get("command")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let args = action.get("args").cloned().unwrap_or_else(|| json!({}));
                    let res = if command.is_empty() {
                        Err("No browser command was given.".to_string())
                    } else {
                        let shared = app.state::<Shared>();
                        bridge::send_command(&shared.bridge, &command, &args).await
                    };
                    if is_cancelled(app, ctl, task_id) {
                        return Ok(Outcome::Stopped);
                    }
                    match res {
                        Ok(data) => {
                            let preview: String = data.to_string().chars().take(160).collect();
                            emit_active(
                                app,
                                ctl,
                                task_id,
                                json!({"type": "result", "step_id": step_id, "ok": true,
                                       "detail": format!("Browser: {command}")}),
                            );
                            push_history(
                                &mut history,
                                &format!("browser.{command}"),
                                &note,
                                &format!("ok: {preview}"),
                            );
                        }
                        Err(e) => {
                            emit_active(
                                app,
                                ctl,
                                task_id,
                                json!({"type": "result", "step_id": step_id, "ok": false,
                                       "detail": format!("{e} Use screen actions instead.")}),
                            );
                            push_history(
                                &mut history,
                                &format!("browser.{command}"),
                                &note,
                                &format!("fail: {e}"),
                            );
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    continue;
                }
                _ => {}
            }

            // ---------- Repeated click guard ----------
            let simple_click = matches!(kind.as_str(), "click" | "double_click" | "right_click");
            let click_pos = if simple_click {
                Some((
                    action.get("x").and_then(|v| v.as_f64()).unwrap_or(500.0),
                    action.get("y").and_then(|v| v.as_f64()).unwrap_or(500.0),
                ))
            } else {
                None
            };
            if let (Some((cx, cy)), Some((lk, lx, ly))) = (click_pos, last_click.as_ref()) {
                if lk == &kind && (lx - cx).abs() <= 6.0 && (ly - cy).abs() <= 6.0 {
                    emit_active(
                        app,
                        ctl,
                        task_id,
                        json!({"type": "result", "step_id": step_id, "ok": false,
                               "detail": "Skipped the same click as the previous action."}),
                    );
                    push_history(
                        &mut history,
                        &kind,
                        &note,
                        "skipped: same click as the previous action; choose a different control or next_step",
                    );
                    repeat_skips += 1;
                    if repeat_skips >= 2 {
                        // The model keeps the same repeated click: treat the step
                        // as already done and move on instead of clicking again.
                        step_done = true;
                        if si + 1 >= steps.len() {
                            // Do not run the extra answer/scroll pass for a
                            // finished action task whose last step was skipped.
                            outcome = Outcome::Done("Done.".to_string());
                            stop_loop = true;
                        }
                        break;
                    }
                    continue;
                }
            }

            // ---------- Risk gate ----------
            let settings = {
                let shared = app.state::<Shared>();
                let s = shared.settings.lock().unwrap().clone();
                s
            };
            let front = risk::frontmost_app();
            let reasons = risk::check(&action, goal, &settings, &front);
            let need_confirm = match settings.confirm_mode.as_str() {
                "all" => true,
                "never" => false,
                _ => !reasons.is_empty(),
            };
            if need_confirm {
                let id = uuid::Uuid::new_v4().to_string();
                let (tx, rx) = oneshot::channel::<bool>();
                {
                    let shared = app.state::<Shared>();
                    shared.confirms.lock().unwrap().insert(id.clone(), tx);
                }
                let shown = if reasons.is_empty() {
                    vec!["Confirm every action is on.".to_string()]
                } else {
                    reasons.clone()
                };
                set_status(
                    app,
                    ctl,
                    task_id,
                    Status::WaitingConfirm,
                    "Waiting for your approval",
                )
                .await;
                emit_active(
                    app,
                    ctl,
                    task_id,
                    json!({"type": "confirm", "id": id, "action": action, "goal": goal,
                           "risky": !reasons.is_empty(), "reasons": shown}),
                );
                match wait_bool(app, ctl, task_id, rx).await {
                    Some(true) => {
                        if is_cancelled(app, ctl, task_id) {
                            return Ok(Outcome::Stopped);
                        }
                        set_status(app, ctl, task_id, Status::Running, "Approved. Working...").await;
                    }
                    Some(false) => {
                        if is_cancelled(app, ctl, task_id) {
                            return Ok(Outcome::Stopped);
                        }
                        emit_active(
                            app,
                            ctl,
                            task_id,
                            json!({"type": "result", "step_id": step_id, "ok": false,
                                   "detail": "You rejected this action."}),
                        );
                        push_history(&mut history, &kind, &note, "rejected by the user");
                        set_status(app, ctl, task_id, Status::Running, "Trying another way").await;
                        continue;
                    }
                    None => {
                        {
                            let shared = app.state::<Shared>();
                            shared.confirms.lock().unwrap().remove(&id);
                        }
                        if is_cancelled(app, ctl, task_id) {
                            return Ok(Outcome::Stopped);
                        }
                        return Ok(Outcome::Failed("The confirmation was closed.".into()));
                    }
                }
            }

            // ---------- Act ----------
            let geom = shot.geom;
            let res = if kind == "wait" {
                // Wait can sleep for seconds; let stop answer without blocking on it.
                if is_cancelled(app, ctl, task_id) {
                    return Ok(Outcome::Stopped);
                }
                input::execute_action(&action, &geom)
            } else {
                // Serialize with cancel: either the action runs before the stop, or not at all.
                let shared = app.state::<Shared>();
                let _guard = shared.task_event_lock.lock().unwrap();
                if is_cancelled(app, ctl, task_id) {
                    return Ok(Outcome::Stopped);
                }
                let pointer_move = matches!(
                    kind.as_str(),
                    "click" | "double_click" | "right_click" | "drag" | "scroll"
                );
                // If typing and no text field has focus, click a visible field
                // first (a search bar, for example). This fixes typing into an
                // unfocused window. Spotlight and Notes already have focus.
                let auto_focus = if kind == "type"
                    && text_step_mode
                    && !ax::focused_is_text_input()
                {
                    let hint = format!("{step_title} {note}");
                    ui_text
                        .as_deref()
                        .and_then(|ctx| text_field_center(ctx, &hint))
                } else {
                    None
                };
                // Hide the real pointer during the action; Sidekick's cursor
                // glides to the target and the real pointer comes back where it was.
                let _hidden = if pointer_move || auto_focus.is_some() {
                    Some(input::HiddenCursor::hide())
                } else {
                    None
                };
                let travel = if let Some((fx, fy)) = auto_focus {
                    let focus = json!({"action": "click", "x": fx, "y": fy, "say": "Focus the text field"});
                    let t = emit_cursor_for(app, &focus, "click", &mut last_cursor);
                    std::thread::sleep(Duration::from_millis(t + 20));
                    let _ = input::execute_action(&focus, &geom);
                    std::thread::sleep(Duration::from_millis(90));
                    emit_cursor_for(app, &action, &kind, &mut last_cursor);
                    0
                } else {
                    emit_cursor_for(app, &action, &kind, &mut last_cursor)
                };
                if pointer_move {
                    // Let the cursor arrive before the click lands.
                    std::thread::sleep(Duration::from_millis(travel + 25));
                } else if auto_focus.is_none()
                    && matches!(kind.as_str(), "type" | "key" | "hotkey")
                {
                    std::thread::sleep(Duration::from_millis(60));
                }
                input::execute_action(&action, &geom)
            };
            actions_used += 1;
            let mut exec_ok = false;
            if res.is_ok() {
                if let Some((cx, cy)) = click_pos {
                    last_click = Some((kind.clone(), cx, cy));
                } else {
                    // Another kind of action happened, so the same click is fresh again.
                    last_click = None;
                }
            }
            match res {
                Ok(detail) => {
                    exec_ok = true;
                    emit_active(
                        app,
                        ctl,
                        task_id,
                        json!({"type": "result", "step_id": step_id, "ok": true, "detail": detail}),
                    );
                    push_history(&mut history, &kind, &note, "ok");
                }
                Err(e) => {
                    emit_active(
                        app,
                        ctl,
                        task_id,
                        json!({"type": "result", "step_id": step_id, "ok": false, "detail": e.clone()}),
                    );
                    push_history(&mut history, &kind, &note, &format!("fail: {e}"));
                }
            }
            if exec_ok && kind == "open_app" {
                if let Some(app) = action.get("app").and_then(|v| v.as_str()) {
                    wait_for_frontmost(&input::canonical_app_name(app), 2200).await;
                }
            }
            let settle = if text_step_mode { 200 } else { 350 };
            tokio::time::sleep(Duration::from_millis(settle)).await;
            if is_cancelled(app, ctl, task_id) {
                return Ok(Outcome::Stopped);
            }

            // ---------- Verify ----------
            if exec_ok && kind != "wait" {
                if text_step_mode {
                    // Text mode: only a real Accessibility change counts as
                    // progress. A pure map pan or zoom (pixels only) is not a
                    // finished step, so the agent corrects a wrong click.
                    if let (Some(before), Some(after)) = (ui_text.as_deref(), ax::context()) {
                        if screen_changed_by_ax(before, &after) {
                            emit_active(
                                app,
                                ctl,
                                task_id,
                                json!({"type": "result", "step_id": step_id, "ok": true,
                                       "detail": "Step done: Screen changed"}),
                            );
                            step_done = true;
                            break;
                        }
                    }
                } else if let Ok(after) = capture::capture_screen() {
                    if is_cancelled(app, ctl, task_id) {
                        return Ok(Outcome::Stopped);
                    }
                    let vbody = json!({
                        "goal": goal, "step": step_title,
                        "before_b64": shot.b64.clone(), "after_b64": after.b64,
                        "action": action
                    });
                    let verify = request_task(
                        app,
                        ctl,
                        task_id,
                        reqwest::Method::POST,
                        "/verify",
                        vbody,
                    )
                    .await;
                    if is_cancelled(app, ctl, task_id) {
                        return Ok(Outcome::Stopped);
                    }
                    if let Ok(v) = verify {
                        forward_note(app, ctl, task_id, &v);
                        let done = v.get("done").and_then(|x| x.as_bool()).unwrap_or(false);
                        let reason = v
                            .get("reason")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string();
                        // "assumed" means no verifier model is available.
                        if done && reason != "assumed" {
                            emit_active(
                                app,
                                ctl,
                                task_id,
                                json!({"type": "result", "step_id": step_id, "ok": true,
                                       "detail": format!("Step done: {reason}")}),
                            );
                            step_done = true;
                            break;
                        }
                    }
                }
            }
        }

        if !step_done && !stop_loop && !teach {
            // The retries ran out without a verified result. Do not move on
            // and claim success: mark the step failed and end honestly.
            outcome = Outcome::Failed(format!("Could not finish the step: {step_title}"));
            stop_loop = true;
            emit_active(
                app,
                ctl,
                task_id,
                json!({"type": "step", "step_id": step_id, "title": step_title, "status": "failed"}),
            );
            break 'outer;
        }
        if stop_loop {
            if step_done {
                emit_active(
                    app,
                    ctl,
                    task_id,
                    json!({"type": "step", "step_id": step_id, "title": step_title, "status": "done"}),
                );
            }
            break 'outer;
        }
        if is_cancelled(app, ctl, task_id) {
            return Ok(Outcome::Stopped);
        }
        emit_active(
            app,
            ctl,
            task_id,
            json!({"type": "step", "step_id": step_id, "title": step_title, "status": "done"}),
        );
    }

    if !stop_loop {
        outcome = Outcome::Done("All steps finished.".into());
    }
    // If the plan ended without a spoken answer, summarize the visible screen.
    if !teach && cfg!(target_arch = "x86_64") {
        let local = {
            let shared = app.state::<Shared>();
            let is_local = shared.settings.lock().unwrap().model_mode == "local";
            is_local
        };
        let last_step_is_read = steps.last().map(|(_, t)| is_read_step(t)).unwrap_or(false);
        // Action-only tasks are done once their steps finish; skip an extra
        // slow model call just to say "Done." A read step already answers.
        let needs_answer = last_step_is_read
            && matches!(&outcome, Outcome::Done(s) if s == "All steps finished.");
        if local && needs_answer {
            let ctx = read_all_screen_context(app, ctl, task_id).await;
            if is_cancelled(app, ctl, task_id) {
                return Ok(Outcome::Stopped);
            }
            if let Some(ctx) = ctx {
                set_status(app, ctl, task_id, Status::Running, "Writing the answer").await;
                match request_task(
                    app,
                    ctl,
                    task_id,
                    reqwest::Method::POST,
                    "/answer",
                    json!({"goal": goal, "ui_text": ctx, "history": history}),
                )
                .await
                {
                    Ok(v) => {
                        if is_cancelled(app, ctl, task_id) {
                            return Ok(Outcome::Stopped);
                        }
                        forward_note(app, ctl, task_id, &v);
                        let answer = v
                            .get("answer")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        if !answer.is_empty() {
                            if answer_looks_incomplete(&answer) {
                                outcome = Outcome::Failed(format!(
                                    "I could not finish that on screen. {answer}"
                                ));
                            } else {
                                outcome = Outcome::Done(answer);
                            }
                        }
                    }
                    Err(_) => {
                        if is_cancelled(app, ctl, task_id) {
                            return Ok(Outcome::Stopped);
                        }
                    }
                }
            }
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolled_elements_are_merged_once() {
        let first = "App: Weather — window \"Weather\"\nElements:\n- text \"Today\" (500,400)\n- cell \"Sun\" (500,500)\n";
        let next = "App: Weather — window \"Weather\"\nElements:\n- text \"Today\" (500,200)\n- cell \"Sun\" (500,300)\n- cell \"Mon\" = \"Rain 75%\" (500,600)\n";
        let mut combined = first.to_string();
        let mut seen: HashSet<String> = first
            .lines()
            .map(context_line_key)
            .filter(|l| l.starts_with("- "))
            .map(|l| l.to_string())
            .collect();
        assert_eq!(append_new_lines(&mut combined, &mut seen, next), 1);
        assert!(combined.contains("- cell \"Mon\" = \"Rain 75%\" (500,600)"));
        assert_eq!(combined.matches("\"Today\"").count(), 1);
        assert_eq!(combined.matches("\"Sun\"").count(), 1);
        assert_eq!(append_new_lines(&mut combined, &mut seen, next), 0);
    }

    #[test]
    fn incomplete_answers_are_recognized() {
        let maps = "The screen does not show driving time to Miami or any route information. Use the 'Directions' button to search for Miami and get driving time.";
        assert!(answer_looks_incomplete(maps));
        assert!(answer_looks_incomplete("Not found: click the Directions button to show the route."));
        assert!(answer_looks_incomplete("The driving time is not visible on this screen."));
        assert!(!answer_looks_incomplete("Driving from here to Miami takes about 1 hr 52 min."));
        assert!(!answer_looks_incomplete("The forecast shows rain on Thursday at 75%."));
    }

    #[test]
    fn ax_verify_requires_real_ui_change_not_map_pan() {
        let before = "App: Maps — window \"Panama City Beach\"\n- text \"Search\" (120,80)\n- button \"Directions\" (130,90)\n- text \"Panama City Beach\" (500,400)\n";
        // Only coordinates moved (a map pan or zoom): same elements.
        let after_pan = "App: Maps — window \"Panama City Beach\"\n- text \"Search\" (125,82)\n- button \"Directions\" (135,92)\n- text \"Panama City Beach\" (510,410)\n";
        assert!(!screen_changed_by_ax(before, after_pan));
        // Typing changes the field value.
        let before_field = "App: Maps\n- text field \"Search\" (185,65) = \"\"\n- button \"Directions\" (120,80)\n";
        let after_field = "App: Maps\n- text field \"Search\" (185,65) = \"Miami\"\n- button \"Directions\" (120,80)\n";
        assert!(screen_changed_by_ax(before_field, after_field));
        // A route card adds multiple new elements.
        let after_route = "App: Maps — window \"Miami\"\n- text \"Search\" (120,80)\n- button \"Directions\" (130,90)\n- text \"Fastest route\" (300,300)\n- text \"1 hr 52 min\" (320,340)\n- text \"106 mi\" (320,370)\n";
        assert!(screen_changed_by_ax(before, after_route));
        assert!(!screen_changed_by_ax("", after_route));
    }

    #[test]
    fn finds_text_field_center_from_ax_context() {
        let ctx = "App: Maps\n- text \"Search the map\" (600,40)\n- button \"Directions\" (120,80)\n- text field \"Search\" (185,65) = \"\"\n- text area \"Notes\" (500,300) = \"draft (1)\"\n";
        assert_eq!(text_field_center(ctx, "Type Miami in the search bar"), Some((185.0, 65.0)));
        assert_eq!(text_field_center(ctx, "Write a note"), Some((500.0, 300.0)));
        // Generic typing must not click an unrelated search box.
        assert_eq!(text_field_center(ctx, "Type hello"), None);
        // A value ending in ")" must not hide the field coordinates.
        let paren = "App: Notes\n- text area \"Note\" (420,380) = \"see (1)\"\n";
        assert_eq!(text_field_center(paren, "Type hello in the Note field"), Some((420.0, 380.0)));
        let only_area = "App: Notes\n- text area \"Note\" (400,400)\n";
        assert_eq!(text_field_center(only_area, "Type hi"), None);
        assert_eq!(text_field_center("App: Maps\n- button \"Go\" (1,2)\n", "Type hi"), None);
        assert!(is_read_step("What's the weather in Miami?"));
        assert!(is_read_step("How long does the drive take?"));
        assert!(is_read_step("Read the driving time"));
        assert!(!is_read_step("Click the Directions button"));
    }
}
