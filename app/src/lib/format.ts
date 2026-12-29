// Plain-word formatters for actions, keys and long text.
import type { Action } from "./api";

const KEY_NAMES: Record<string, string> = {
  enter: "Enter",
  return: "Enter",
  tab: "Tab",
  esc: "Esc",
  escape: "Esc",
  backspace: "Delete",
  delete: "Fn+Delete",
  space: "Space",
  up: "↑",
  down: "↓",
  left: "←",
  right: "→",
  home: "Home",
  end: "End",
  pageup: "Page Up",
  pagedown: "Page Down",
};

const MOD_SYMBOLS: Record<string, string> = {
  cmd: "⌘",
  command: "⌘",
  meta: "⌘",
  ctrl: "⌃",
  control: "⌃",
  opt: "⌥",
  option: "⌥",
  alt: "⌥",
  shift: "⇧",
  fn: "fn",
};

export function keyLabel(key: string): string {
  const lower = key.toLowerCase();
  return KEY_NAMES[lower] ?? (lower.length === 1 ? lower.toUpperCase() : key);
}

export function formatHotkey(keys: string[]): string {
  return keys
    .map((k) => MOD_SYMBOLS[k.toLowerCase()] ?? keyLabel(k))
    .join("");
}

const BROWSER_TEXT: Record<string, string> = {
  "tabs.list": "List browser tabs",
  "tabs.switch": "Switch browser tab",
  "tabs.read": "Read the page",
  "tabs.close": "Close the browser tab",
};

function short(text: string | undefined, max = 56): string {
  if (!text) return "";
  const clean = text.replace(/\s+/g, " ").trim();
  return clean.length > max ? clean.slice(0, max - 1) + "…" : clean;
}

function pct(n: number | undefined): string {
  return n === undefined ? "?" : `${Math.round((n / 1000) * 100)}%`;
}

export type ActionIconName =
  | "pointer"
  | "keyboard"
  | "scroll"
  | "clock"
  | "globe"
  | "check"
  | "help"
  | "sparkle";

export interface ActionDescription {
  text: string;
  icon: ActionIconName;
  detail?: string;
}

/** Turn an agent action into one short line in plain words. */
export function describeAction(action: Action): ActionDescription {
  switch (action.action) {
    case "click":
      return { text: `Click at ${pct(action.x)}, ${pct(action.y)}`, icon: "pointer" };
    case "double_click":
      return { text: `Double-click at ${pct(action.x)}, ${pct(action.y)}`, icon: "pointer" };
    case "right_click":
      return { text: `Right-click at ${pct(action.x)}, ${pct(action.y)}`, icon: "pointer" };
    case "drag":
      return {
        text: `Drag from ${pct(action.x)}, ${pct(action.y)} to ${pct(action.x2)}, ${pct(action.y2)}`,
        icon: "pointer",
      };
    case "scroll": {
      const dir = action.direction ?? "down";
      const amount = action.amount ?? 3;
      return { text: `Scroll ${dir} ${amount} ${amount === 1 ? "line" : "lines"}`, icon: "scroll" };
    }
    case "type":
      return {
        text: `Type “${short(action.text, 48)}”`,
        icon: "keyboard",
        detail: action.text && action.text.length > 48 ? action.text : undefined,
      };
    case "key":
      return { text: `Press ${keyLabel(action.key ?? "")}`, icon: "keyboard" };
    case "hotkey":
      return { text: `Press ${formatHotkey(action.keys ?? [])}`, icon: "keyboard" };
    case "open_app":
      return { text: `Open ${short(action.app ?? "app", 36)}`, icon: "sparkle" };
    case "wait":
      return { text: `Wait ${action.seconds ?? 1}s`, icon: "clock" };
    case "browser": {
      const cmd = action.command ?? "";
      const args = action.args ?? {};
      let text = BROWSER_TEXT[cmd] ?? `Browser: ${cmd || "command"}`;
      if (cmd === "tabs.open" && typeof args.url === "string") {
        text = `Open tab ${short(args.url, 40)}`;
      } else if (cmd === "tabs.navigate" && typeof args.url === "string") {
        text = `Go to ${short(args.url, 40)}`;
      }
      return { text, icon: "globe" };
    }
    case "done":
      return { text: "Finish task", icon: "check" };
    case "next_step":
      return { text: "Step already done", icon: "check" };
    case "ask":
      return { text: "Ask you a question", icon: "help" };
    case "annotate":
      return { text: "Point it out on screen", icon: "sparkle" };
    default:
      return { text: String(action.action ?? "Action"), icon: "sparkle" };
  }
}

/** Risk reason codes returned by the backend in plain words. */
export function humanizeReason(reason: string): string {
  const map: Record<string, string> = {
    delete: "It may delete something.",
    send: "It may send a message or email.",
    buy: "It may buy or pay for something.",
    pay: "It may pay for something.",
    install: "It may install or change software.",
    settings: "It may change system settings.",
    close_unsaved: "It may close work that is not saved.",
    terminal: "It may run a terminal command.",
    blocklist: "It targets an app on your block list.",
    password: "It touches a password field.",
    destructive: "It may change or remove files.",
    injection: "Text on screen may be telling it what to do.",
    type: "Typing text can change data.",
    submit: "It may submit a form.",
  };
  const key = reason.toLowerCase();
  if (map[key]) return map[key];
  if (key.includes("delete") || key.includes("remove")) return "It may delete something.";
  return reason.charAt(0).toUpperCase() + reason.slice(1) + ".";
}

/** Shorten the middle of a long path or title, keeping both ends. */
export function middleTruncate(text: string, max = 44): string {
  if (text.length <= max) return text;
  const keep = max - 1;
  const front = Math.ceil(keep * 0.55);
  const back = keep - front;
  return text.slice(0, front) + "…" + text.slice(text.length - back);
}

export function backendLabel(name: string | undefined | null): string {
  switch ((name ?? "").toLowerCase()) {
    case "llamacpp":
      return "local";
    case "ollama":
      return "Ollama";
    case "mlx":
      return "local · MLX";
    case "cloud":
      return "cloud key";
    case "mock":
      return "mock engine";
    case "none":
    case "":
      return "no model";
    default:
      return name ?? "no model";
  }
}

/** Trim a model display name for the small header badge. */
export function shortModelName(name: string | undefined | null): string {
  if (!name) return "";
  return name
    .replace(/\s*Instruct\b/i, "")
    .replace(/\s+\(.*\)\s*$/, "")
    .trim();
}

export function uid(prefix: string): string {
  return `${prefix}-${Date.now().toString(36)}-${Math.random()
    .toString(36)
    .slice(2, 7)}`;
}

export function prefersReducedMotion(): boolean {
  return (
    typeof window !== "undefined" &&
    typeof window.matchMedia === "function" &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  );
}

/** Format bytes / gigabytes in a short readable way. */
export function formatGB(gb: number): string {
  if (!Number.isFinite(gb) || gb <= 0) return "unknown size";
  if (gb >= 1) return `${gb.toFixed(1)} GB`;
  return `${Math.round(gb * 1000)} MB`;
}
