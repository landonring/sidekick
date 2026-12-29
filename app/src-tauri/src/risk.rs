// Risk gate: decide which actions need an explicit user confirmation.
use crate::model::Settings;
use serde_json::Value;
use std::process::Command;

/// Words that make a goal, a typed text, or the model's own note risky.
const RISKY_WORDS: &[&str] = &[
    "delete", "erase", "remove", "trash", "format", "wipe", "reset", "uninstall", "install",
    "buy", "pay", "purchase", "checkout", "order", "transfer", "send", "submit", "post",
    "publish", "share", "upload", "close", "quit", "settings", "preferences", "password",
    "credential", "credentials", "keychain",
];

/// Task-level words that make clicks, typing, or Enter risky. Words such as
/// "install", "settings", or "close" count only when the model's own action
/// text mentions them (for example "Click Install"), so a task like "play the
/// bre install playlist" does not ask for approval on every click.
const TASK_RISKY_WORDS: &[&str] = &[
    "delete", "erase", "trash", "format", "wipe", "uninstall", "buy", "pay", "purchase",
    "checkout", "transfer", "send", "submit", "post", "publish", "share", "upload",
    "close", "quit",
];

/// Keys that can have destructive effects on their own.
const RISKY_KEYS: &[&str] = &["delete", "del", "backspace", "enter", "return"];

fn contains_word(haystack: &str, word: &str) -> bool {
    let h = haystack.to_lowercase();
    let mut start = 0usize;
    while let Some(pos) = h[start..].find(word) {
        let before_ok = pos == 0
            || !h.as_bytes()[start + pos - 1].is_ascii_alphanumeric();
        let end = start + pos + word.len();
        let after_ok = end >= h.len() || !h.as_bytes()[end].is_ascii_alphanumeric();
        if before_ok && after_ok {
            return true;
        }
        start += pos + 1;
    }
    false
}

fn words_in(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for w in RISKY_WORDS {
        if contains_word(text, w) {
            found.push((*w).to_string());
        }
    }
    found
}

fn words_in_set(text: &str, set: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    for w in set {
        if contains_word(text, w) {
            found.push((*w).to_string());
        }
    }
    found
}

/// Remove quoted names (for example Click the 'bre install' playlist) so a
/// playlist or file name does not count as a risky action word.
fn strip_quoted(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        let close = match c {
            '\'' => {
                let opening = i == 0
                    || chars[i - 1].is_whitespace()
                    || matches!(chars[i - 1], '(' | '[' | ':' | ',' | ';');
                if opening && i + 1 < chars.len() && !chars[i + 1].is_whitespace() {
                    Some('\'')
                } else {
                    None
                }
            }
            '"' => Some('"'),
            '‘' | '’' => Some('’'),
            '“' => Some('”'),
            _ => None,
        };
        if let Some(cl) = close {
            if let Some(j) = (i + 1..chars.len()).find(|&j| chars[j] == cl) {
                out.push(' ');
                i = j + 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Push a strong-word reason. Strong words count even inside quotes, so
/// "delete the 'old' note" and "Click 'Delete'" still confirm.
fn task_reasons(reasons: &mut Vec<String>, text: &str) {
    for w in words_in_set(text, TASK_RISKY_WORDS) {
        reasons.push(format!("task mentions \"{w}\""));
    }
}

/// Risk reasons from the model's note for a click-like action.
/// Strong words count anywhere; weaker words such as "install" or "settings"
/// count only when they are not just part of a quoted or named item like the
/// "bre install" playlist.
fn click_say_reasons(reasons: &mut Vec<String>, say: &str) {
    task_reasons(reasons, say);
    let unquoted = strip_quoted(say);
    let object_nouns = [
        "playlist", "song", "track", "album", "artist", "library", "file", "folder",
        "document", "note", "row", "item", "list", "page", "photo", "video", "contact",
        "message",
    ];
    let names_an_item = object_nouns.iter().any(|n| contains_word(&unquoted, n));
    for w in words_in(&unquoted) {
        if TASK_RISKY_WORDS.contains(&w.as_str()) {
            continue;
        }
        if w == "install" && names_an_item {
            continue;
        }
        reasons.push(format!("task mentions \"{w}\""));
    }
    // A quoted control label with no item noun, such as Click the 'Install' button.
    if !names_an_item && contains_word(say, "install") && !contains_word(&unquoted, "install") {
        reasons.push("task mentions \"install\"".into());
    }
}

/// Name of the app in front of the user (without extra permissions).
pub fn frontmost_app() -> String {
    let out = Command::new("lsappinfo").arg("front").output();
    let asn = match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        Err(_) => return String::new(),
    };
    if asn.is_empty() {
        return String::new();
    }
    let info = Command::new("lsappinfo")
        .args(["info", "-only", "name", &asn])
        .output();
    match info {
        Ok(o) => {
            let s = String::from_utf8_lossy(&o.stdout).to_string();
            // Format: "LSDisplayName"="Safari"
            if let Some(eq) = s.find('=') {
                s[eq + 1..].trim().trim_matches('"').to_string()
            } else {
                s.trim().to_string()
            }
        }
        Err(_) => String::new(),
    }
}

pub fn in_blocklist(app_name: &str, settings: &Settings) -> bool {
    if app_name.is_empty() {
        return false;
    }
    let app_l = app_name.to_lowercase();
    settings.blocklist.iter().any(|b| {
        let b = b.trim().to_lowercase();
        !b.is_empty() && (app_l == b || app_l.contains(&b) || b.contains(&app_l))
    })
}

/// Returns a list of plain-language reasons. Empty list = safe to auto-run.
pub fn check(action: &Value, goal: &str, settings: &Settings, front_app: &str) -> Vec<String> {
    let mut reasons: Vec<String> = Vec::new();
    let kind = action.get("action").and_then(|v| v.as_str()).unwrap_or("");
    let say = action.get("say").and_then(|v| v.as_str()).unwrap_or("");
    let text = action.get("text").and_then(|v| v.as_str()).unwrap_or("");

    match kind {
        "done" | "ask" | "annotate" | "browser" | "wait" => {}
        "click" | "double_click" | "right_click" | "drag" | "scroll" => {
            // The model's own note describes the control (for example "Click
            // Install"); the goal only adds strong destructive words.
            click_say_reasons(&mut reasons, say);
            task_reasons(&mut reasons, goal);
        }
        "type" => {
            task_reasons(&mut reasons, &format!("{goal} {say}"));
            for w in words_in(text) {
                // Searching for a name with "install" in it is not an install.
                if w != "install" {
                    reasons.push(format!("text contains \"{w}\""));
                }
            }
            // Shell-looking text in Terminal is covered by the blocklist.
        }
        "key" => {
            let key = action.get("key").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
            if RISKY_KEYS.contains(&key.as_str()) {
                task_reasons(&mut reasons, goal);
            }
        }
        "hotkey" => {
            let keys: Vec<String> = action
                .get("keys")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(|s| s.to_lowercase()))
                        .collect()
                })
                .unwrap_or_default();
            let has = |m: &str| keys.iter().any(|k| k == m);
            if (has("cmd") || has("command")) && (has("q") || has("w") || has("delete") || has("backspace")) {
                reasons.push("shortcut closes or quits the app".into());
            }
            if (has("cmd") || has("command")) && has("space") {
                reasons.push("shortcut opens Spotlight".into());
            }
        }
        _ => {}
    }

    if in_blocklist(front_app, settings) {
        reasons.push(format!("{front_app} is on the blocklist"));
    }
    if (kind == "type" || kind == "key" || kind == "hotkey") && crate::input::secure_input_enabled() {
        reasons.push("a password field is focused".into());
    }

    reasons.sort();
    reasons.dedup();
    reasons
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn settings() -> Settings {
        let mut s = Settings::default();
        s.blocklist = vec!["Terminal".into(), "1Password".into()];
        s
    }

    #[test]
    fn safe_click_in_notes_is_not_risky() {
        let r = check(&json!({"action": "click", "x": 10, "y": 20}), "open notes and write hi", &settings(), "Notes");
        assert!(r.is_empty(), "{r:?}");
    }

    #[test]
    fn delete_goal_makes_click_risky() {
        let r = check(&json!({"action": "click", "say": "Delete the old note"}), "delete the old note", &settings(), "Notes");
        assert!(!r.is_empty());
    }

    #[test]
    fn typed_risky_word_is_risky() {
        let r = check(&json!({"action": "type", "text": "please send the report"}), "write a quick note", &settings(), "Notes");
        assert!(r.iter().any(|x| x.contains("send")));
    }

    #[test]
    fn install_playlist_task_is_not_risky() {
        let goal = "Open spotify and start playing the bre install playlist";
        let click = check(
            &json!({"action": "click", "x": 627, "y": 256, "say": "Clicking the 'bre install' playlist"}),
            goal,
            &settings(),
            "Spotify",
        );
        assert!(click.is_empty(), "{click:?}");
        let search = check(
            &json!({"action": "click", "x": 640, "y": 230, "say": "Clicking on 'Search' in the library"}),
            goal,
            &settings(),
            "Spotify",
        );
        assert!(search.is_empty(), "{search:?}");
        let typed = check(
            &json!({"action": "type", "text": "bre install", "say": "Typing the playlist name"}),
            goal,
            &settings(),
            "Spotify",
        );
        let typed: Vec<_> = typed.into_iter().filter(|r| !r.contains("password field")).collect();
        assert!(typed.is_empty(), "{typed:?}");
        let enter = check(&json!({"action": "key", "key": "enter"}), goal, &settings(), "Spotify");
        let enter: Vec<_> = enter.into_iter().filter(|r| !r.contains("password field")).collect();
        assert!(enter.is_empty(), "{enter:?}");
    }

    #[test]
    fn clicking_an_install_button_still_asks() {
        for say in ["Click the Install button", "Click the 'Install' button"] {
            let r = check(
                &json!({"action": "click", "x": 10, "y": 10, "say": say}),
                "get the app",
                &settings(),
                "Installer",
            );
            assert!(r.iter().any(|x| x.contains("install")), "{say}: {r:?}");
        }
    }

    #[test]
    fn quoted_delete_and_unquoted_playlist_names() {
        let del = check(
            &json!({"action": "click", "say": "Click 'Delete'"}),
            "clean up my notes",
            &settings(),
            "Notes",
        );
        assert!(del.iter().any(|x| x.contains("delete")), "{del:?}");
        let unquoted = check(
            &json!({"action": "click", "say": "Clicking the bre install playlist"}),
            "open spotify and play the bre install playlist",
            &settings(),
            "Spotify",
        );
        assert!(unquoted.is_empty(), "{unquoted:?}");
    }

    #[test]
    fn blocklisted_app_is_risky() {
        let r = check(&json!({"action": "click"}), "open a new tab", &settings(), "Terminal");
        assert!(r.iter().any(|x| x.contains("blocklist")));
    }

    #[test]
    fn cmd_q_is_risky() {
        let r = check(&json!({"action": "hotkey", "keys": ["cmd", "q"]}), "close the app", &settings(), "Notes");
        assert!(r.iter().any(|x| x.contains("quits")));
    }

    #[test]
    fn non_actions_are_safe() {
        let s = settings();
        for a in [json!({"action": "done"}), json!({"action": "ask", "text": "delete?"}), json!({"action": "annotate"})] {
            assert!(check(&a, "delete everything", &s, "Terminal").iter().all(|x| !x.contains("mentions")));
        }
    }

    #[test]
    fn word_boundary() {
        assert!(contains_word("please delete it", "delete"));
        assert!(!contains_word("undeleted", "delete"));
    }
}
