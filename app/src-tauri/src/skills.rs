// Fast, deterministic paths for common macOS goals.
//
// These helpers skip slow model calls for simple tasks such as opening an app
// or asking Apple Maps for driving directions. Every function here is pure so
// the routing and parsing can be unit tested without touching the desktop.
use regex::Regex;
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq)]
pub struct MapsRoute {
    /// Starting place. None means the current location ("here").
    pub from: Option<String>,
    /// Destination as written by the user.
    pub to: String,
}

fn collapse_space(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn trim_words(text: &str) -> String {
    text.trim()
        .trim_matches(|c: char| {
            matches!(c, '"' | '\'' | '`' | '.' | '!' | '?' | ',' | ';' | ':' | '(' | ')')
        })
        .trim()
        .to_string()
}

fn is_current_location(text: &str) -> bool {
    let low = text.trim().to_lowercase();
    matches!(
        low.as_str(),
        "here"
            | "my location"
            | "current location"
            | "my current location"
            | "current position"
            | "my position"
            | "me"
            | "this location"
            | "where i am"
    )
}

/// "Apple Maps" is not the app's name on disk ("Maps"), but users write it.
fn strip_leading_the(text: &str) -> &str {
    let trimmed = text.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() > 4 && bytes[..4].eq_ignore_ascii_case(b"the ") {
        &trimmed[4..]
    } else {
        trimmed
    }
}

fn clean_place(raw: &str, cut_markers: &[&str]) -> String {
    let mut end = raw.len();
    let lower = raw.to_ascii_lowercase();
    for marker in cut_markers {
        if let Some(i) = lower.find(marker) {
            end = end.min(i);
        }
    }
    // Stop at the end of a sentence. A period inside a name ("St. Louis")
    // is kept because it is not followed by whitespace or end of text.
    let mut slice = &raw[..end];
    if let Some(i) = slice.find(['?', '!']) {
        slice = &slice[..i];
    }
    let trimmed = slice.trim().trim_end_matches('.');
    let cleaned = trim_words(strip_leading_the(trimmed));
    let clipped: String = cleaned.chars().take(80).collect();
    collapse_space(&clipped)
}

fn clean_destination(raw: &str) -> String {
    clean_place(
        raw,
        &[
            " from ",
            " on apple maps",
            " in apple maps",
            " on maps",
            " in maps",
            " in apple",
            " using ",
            " in chrome",
            " on chrome",
            " in safari",
            " on safari",
            " in google",
            " on google",
            " and then ",
            " then ",
            " and show ",
        ],
    )
}

fn clean_source(raw: &str) -> String {
    clean_place(
        raw,
        &[
            " to ",
            " in ",
            " on ",
            " using ",
            " then ",
            " and ",
            " in apple maps",
        ],
    )
}

fn split_from_to(rest: &str) -> Option<MapsRoute> {
    let lower = rest.to_ascii_lowercase();
    let i = lower.find(" to ")?;
    let from = clean_source(&rest[..i]);
    let to = clean_destination(&rest[i + 4..]);
    if to.is_empty() {
        return None;
    }
    let from = if from.is_empty() || is_current_location(&from) {
        None
    } else {
        Some(from)
    };
    Some(MapsRoute { from, to })
}

/// Recognize driving/route goals that Apple Maps can open directly, such as
/// "Open Apple Maps and show me how long it will take to drive to Miami from
/// here." Returns None for browser/web-map goals and other tasks.
pub fn maps_route(goal: &str) -> Option<MapsRoute> {
    let lower = goal.to_ascii_lowercase();
    if lower.contains("google maps")
        || lower.contains("in chrome")
        || lower.contains("on chrome")
        || lower.contains("in safari")
        || lower.contains("on safari")
        || lower.contains("in browser")
        || lower.contains("on the web")
        || lower.contains("website")
        || lower.contains("walking")
        || lower.contains("transit")
        || lower.contains("bike")
        || lower.contains("cycling")
    {
        return None;
    }
    let has_route_word = lower.contains("drive")
        || lower.contains("driving")
        || lower.contains("direction")
        || lower.contains("route")
        || lower.contains("maps");
    if !has_route_word {
        return None;
    }

    for prefix in ["drive from ", "driving from ", "directions from ", "route from "] {
        if let Some(i) = lower.find(prefix) {
            if let Some(route) = split_from_to(&goal[i + prefix.len()..]) {
                return Some(route);
            }
        }
    }
    for prefix in [
        "how long it will take to drive to ",
        "how long it takes to drive to ",
        "how long to drive to ",
        "how long does it take to drive to ",
        "driving time to ",
        "drive time to ",
        "drive to ",
        "driving to ",
        "directions to ",
        "route to ",
    ] {
        if let Some(i) = lower.find(prefix) {
            let rest = &goal[i + prefix.len()..];
            let to = clean_destination(rest);
            if to.is_empty() {
                continue;
            }
            let rest_lower = rest.to_ascii_lowercase();
            let from = rest_lower.find(" from ").and_then(|fi| {
                let tail = &rest[fi + 6..];
                let src = clean_source(tail);
                if src.is_empty() || is_current_location(&src) {
                    None
                } else {
                    Some(src)
                }
            });
            return Some(MapsRoute { from, to });
        }
    }
    None
}

/// Percent-encode one URL query value (RFC 3986 unreserved characters kept).
pub fn encode_query_value(value: &str) -> String {
    let mut out = String::new();
    for b in value.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// Apple Maps URL that opens directly in driving directions.
pub fn maps_url(route: &MapsRoute) -> String {
    let start = route
        .from
        .as_deref()
        .map(|s| s.to_string())
        .unwrap_or_else(|| "Current Location".to_string());
    format!(
        "maps://?saddr={}&daddr={}&dirflg=d",
        encode_query_value(&start),
        encode_query_value(&route.to)
    )
}

pub fn route_say(route: &MapsRoute) -> String {
    match route.from.as_deref() {
        Some(from) => format!("Opening driving directions from {from} to {}.", route.to),
        None => format!("Opening driving directions from here to {}.", route.to),
    }
}

pub fn route_answer(route: &MapsRoute, duration: &str, distance: Option<&str>) -> String {
    let origin = route.from.as_deref().unwrap_or("here");
    let dist = distance
        .map(|d| format!(" ({d})"))
        .unwrap_or_default();
    format!(
        "Driving from {origin} to {} takes about {duration}{dist}.",
        route.to
    )
}

fn duration_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(?:(\d{1,2})\s*(?:hr|hrs|hour|hours)\b(?:\s*(\d{1,2})\s*(?:min|mins|minute|minutes)\b)?|(\d{1,3})\s*(?:min|mins|minute|minutes)\b)")
            .expect("duration regex")
    })
}

fn distance_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(\d+(?:\.\d+)?)\s*(?:mi|mile|miles)\b").expect("distance regex")
    })
}

fn normalize_duration(line: &str) -> Option<String> {
    let caps = duration_regex().captures(line)?;
    if let Some(hours) = caps.get(1) {
        let mut out = format!("{} hr", hours.as_str());
        if let Some(mins) = caps.get(2) {
            out.push_str(&format!(" {} min", mins.as_str()));
        }
        Some(out)
    } else {
        caps.get(3).map(|m| format!("{} min", m.as_str()))
    }
}

fn normalize_distance(line: &str) -> Option<String> {
    let caps = distance_regex().captures(line)?;
    let num = caps.get(1)?.as_str();
    Some(format!("{num} mi"))
}

/// Pull the driving duration (and distance when shown) from Apple Maps
/// Accessibility text. Returns (duration, distance).
pub fn extract_route_summary(ctx: &str) -> Option<(String, Option<String>)> {
    let lines: Vec<&str> = ctx.lines().collect();
    let skip = ["walk", "transit", "cycling", "biking", "fare", "toll pass"];
    let mut best: Option<(String, Option<String>)> = None;
    for line in &lines {
        let low = line.to_lowercase();
        if skip.iter().any(|s| low.contains(s)) {
            continue;
        }
        let Some(duration) = normalize_duration(line) else {
            continue;
        };
        let distance = normalize_distance(line);
        let preferred = low.contains("driving")
            || low.contains("drive")
            || low.contains("route")
            || low.contains("fastest")
            || low.contains("via")
            || low.contains("arrive");
        if preferred {
            return Some((duration, distance.or_else(|| {
                lines.iter().find_map(|l| normalize_distance(l))
            })));
        }
        if best.is_none() {
            best = Some((duration, distance));
        }
    }
    let (duration, distance) = best?;
    Some((
        duration,
        distance.or_else(|| lines.iter().find_map(|l| normalize_distance(l))),
    ))
}

/// True when the whole goal is just "open <app>" / "launch <app>".
pub fn simple_open_goal(goal: &str) -> Option<String> {
    let t = goal.trim().trim_end_matches(['.', '!', '?', ' ']);
    let lower = t.to_ascii_lowercase();
    let mut rest: Option<&str> = None;
    for prefix in ["open ", "launch ", "start "] {
        if lower.starts_with(prefix) {
            rest = Some(t[prefix.len()..].trim());
            break;
        }
    }
    let raw = rest?;
    if raw.is_empty() || raw.len() > 34 {
        return None;
    }
    let low = raw.to_ascii_lowercase();
    if low.contains(" and ")
        || low.contains(" then ")
        || low.contains(" to ")
        || low.contains(" in ")
        || low.contains(" on ")
        || low.contains(" with ")
        || low.contains(" for ")
        || low.contains(" from ")
        || raw.contains([',', ';', '\n', '?', '!'])
    {
        return None;
    }
    let mut name = strip_leading_the(raw).trim();
    let mut lname = name.to_ascii_lowercase();
    for suf in [" application", " app", ".app"] {
        if lname.ends_with(suf) {
            name = name[..name.len() - suf.len()].trim();
            lname = name.to_ascii_lowercase();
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
        "new", "file", "folder", "tab", "window", "menu", "search", "url", "page", "site",
        "link", "document", "email", "message", "the", "maps directions", "directions",
    ];
    let words: Vec<&str> = lname.split_whitespace().collect();
    if words.is_empty() || words.iter().any(|w| bad.contains(w)) {
        return None;
    }
    Some(collapse_space(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_maps_goal_and_strips_trailing_from_here() {
        let goal = "Open Apple Maps and show me on Apple Maps how long it will take me to drive to Miami from here.";
        let route = maps_route(goal).expect("maps route");
        assert_eq!(route.to, "Miami");
        assert_eq!(route.from, None);
        let url = maps_url(&route);
        assert_eq!(url, "maps://?saddr=Current%20Location&daddr=Miami&dirflg=d");
        assert!(route_say(&route).contains("from here to Miami"));
    }

    #[test]
    fn detects_from_and_to_goal() {
        let route = maps_route("Get driving directions from Panama City Beach to Miami").unwrap();
        assert_eq!(route.from.as_deref(), Some("Panama City Beach"));
        assert_eq!(route.to, "Miami");
        let url = maps_url(&route);
        assert!(url.contains("saddr=Panama%20City%20Beach"));
        assert!(url.contains("daddr=Miami"));
        assert_eq!(url, "maps://?saddr=Panama%20City%20Beach&daddr=Miami&dirflg=d");
    }

    #[test]
    fn skips_web_maps_goals() {
        assert!(maps_route("Open Google Maps and find driving directions to Miami").is_none());
        assert!(maps_route("Open Apple Maps and get walking directions to Miami").is_none());
        assert!(maps_route("Open Apple Maps").is_none());
    }

    #[test]
    fn extracts_route_time_and_distance() {
        let ctx = "App: Maps — window \"Miami\"\nElements:\n- text \"Options\" (10,10)\n- text \"1 hr 52 min\" (20,20)\n- text \"106 mi\" (30,30)\n- text \"Fastest route\" (40,40)\n";
        let (duration, distance) = extract_route_summary(ctx).unwrap();
        assert_eq!(duration, "1 hr 52 min");
        assert_eq!(distance.as_deref(), Some("106 mi"));
        let single = "App: Maps\n- text \"Fastest route\" (1,2)\n- text \"23 min\" (3,4)\n";
        assert_eq!(extract_route_summary(single), Some(("23 min".into(), None)));
        assert!(extract_route_summary("App: Maps\n- text \"Panama City Beach\"").is_none());
        // Does not take walking time first.
        let mixed = "App: Maps\n- text \"12 min walk\" (1,1)\n- text \"Driving\" (2,2)\n- text \"18 min\" (3,3)\n- text \"6.2 mi\" (4,4)\n";
        let (d, dist) = extract_route_summary(mixed).unwrap();
        assert_eq!(d, "18 min");
        assert_eq!(dist.as_deref(), Some("6.2 mi"));
        let ans = route_answer(&MapsRoute { from: None, to: "Miami".into() }, "1 hr 52 min", Some("106 mi"));
        assert_eq!(ans, "Driving from here to Miami takes about 1 hr 52 min (106 mi).");
    }

    #[test]
    fn recognizes_only_simple_open_goals() {
        assert_eq!(simple_open_goal("Open Apple Maps").as_deref(), Some("Apple Maps"));
        assert_eq!(simple_open_goal("launch the Notes app.").as_deref(), Some("Notes"));
        assert_eq!(simple_open_goal("open Spotify and play music"), None);
        assert_eq!(simple_open_goal("open a new tab"), None);
        assert_eq!(simple_open_goal("open Notes and write hello"), None);
        assert_eq!(simple_open_goal("find directions to Miami"), None);
        assert_eq!(simple_open_goal("open Calendar"), Some("Calendar".into()));
        // Unicode text must not panic in prefix stripping.
        assert_eq!(simple_open_goal("open 東京"), None);
        assert_eq!(maps_route("drive to 東京 from here").unwrap().to, "東京");
    }

    #[test]
    fn encodes_url_values_safely() {
        assert_eq!(encode_query_value("St. Louis, MO"), "St.%20Louis%2C%20MO");
        assert_eq!(encode_query_value("Panama City Beach"), "Panama%20City%20Beach");
    }
}
