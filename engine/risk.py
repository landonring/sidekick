"""Rule-based risk check (second line of defense; Rust has its own rules too)."""
from __future__ import annotations

import json
import re
from typing import Any, Dict, List, Tuple

# (regex, reason). Matched against the action's own words (say/text/keys/args),
# not the goal, so a delete task does not confirm every single click.
RISK_PATTERNS: List[Tuple[str, str]] = [
    (r"\b(delete|erase|trash|wipe|rm -rf|format disk|clear all|remove all)\b", "delete or erase data"),
    (r"\b(send|submit|reply|post|publish|comment|share|tweet|email this)\b", "send or publish something"),
    (r"\b(buy|purchase|pay|checkout|order|subscribe|donate|transfer money)\b", "payment or purchase"),
    (r"\b(install|uninstall|add account|sign in|log in)\b", "install or sign in"),
    (r"\b(settings|preferences|reset|deactivate|change password)\b", "change settings"),
    (r"\b(close|quit|force quit|discard)\b", "close or quit an app"),
    (r"\b(terminal|command line|sudo|shell script|kill process|killall)\b", "terminal command"),
]

DESTRUCTIVE_KEYS = {"delete", "forwarddelete"}
DESTRUCTIVE_HOTKEYS = {
    tuple(sorted(("cmd", "q"))),
    tuple(sorted(("cmd", "w"))),
    tuple(sorted(("cmd", "delete"))),
    tuple(sorted(("cmd", "backspace"))),
    tuple(sorted(("cmd", "option", "esc"))),
    tuple(sorted(("cmd", "shift", "delete"))),
    tuple(sorted(("cmd", "a"))),
}


def _blob(action: Dict[str, Any]) -> str:
    parts: List[str] = []
    for key in ("say", "text", "question", "label"):
        val = action.get(key)
        if isinstance(val, str):
            parts.append(val)
    keys = action.get("keys")
    if isinstance(keys, list):
        parts.append(" ".join(str(k) for k in keys))
    key = action.get("key")
    if isinstance(key, str):
        parts.append(key)
    args = action.get("args")
    if isinstance(args, dict) and args:
        try:
            parts.append(json.dumps(args))
        except Exception:  # noqa: BLE001
            pass
    ann = action.get("annotation")
    if isinstance(ann, dict) and ann.get("text"):
        parts.append(str(ann.get("text")))
    return " ".join(parts).lower()


def check_risk(action: Any, goal: str = "") -> Dict[str, Any]:
    """Return {"risky": bool, "reasons": [...]} for one contract action."""
    reasons: List[str] = []
    if not isinstance(action, dict):
        return {"risky": False, "reasons": reasons}
    name = str(action.get("action") or "").lower()

    def add(reason: str) -> None:
        if reason not in reasons:
            reasons.append(reason)

    if name == "browser":
        cmd = str(action.get("command") or "")
        if cmd == "tabs.close":
            add("close a browser tab")
        if cmd == "tabs.navigate":
            url = str((action.get("args") or {}).get("url") or "").lower()
            if any(w in url for w in ("delete", "checkout", "pay", "buy", "logout", "signout")):
                add("go to a risky page")
                return {"risky": True, "reasons": reasons}

    if name == "key" and str(action.get("key") or "").lower() in DESTRUCTIVE_KEYS:
        add("press the delete key")

    if name == "hotkey":
        keys = action.get("keys")
        if isinstance(keys, list):
            combo = tuple(sorted(str(k).lower() for k in keys))
            if combo in DESTRUCTIVE_HOTKEYS:
                add("use a destructive shortcut")
        # Ctrl/Cmd+C is only harmless for copy; send keys still checked by words below.

    blob = _blob(action)
    for pattern, reason in RISK_PATTERNS:
        if re.search(pattern, blob):
            add(reason)

    # "Select all" changes text; treat as risky only via hotkey list above.
    if name in ("ask", "done", "wait", "annotate"):
        # These do not change anything; still risky if the ask mentions a risky word? No.
        return {"risky": False, "reasons": []}

    return {"risky": bool(reasons), "reasons": reasons}
