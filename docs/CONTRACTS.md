# Sidekick internal contracts (v1)

Shared rules for the Rust app, Python engine, React UI, and Chrome extension.
Change a contract only by updating this file first.

## Ports and auth

| Piece | Address | Auth |
|---|---|---|
| Engine HTTP API | `http://127.0.0.1:47821` | Header `X-Sidekick-Token: <token>` (token random per app launch, passed to engine in env `SIDEKICK_TOKEN`) |
| Extension bridge | `http://127.0.0.1:47820` | Local only, no token (extension on localhost) |

All payloads are JSON, snake_case keys. Timestamps are ISO 8601.

## Shared display geometry

- Screenshot images are resized so the width is `1280` px (or less if smaller).
- Model outputs the click target in **normalized 0..1000** coordinates relative to the image (`x`, `y`).
- Rust converts: `px = norm / 1000 * image_w`, `pt = px * screen_points_w / image_w`.
- Multi-monitor is out of scope. The main display is used.

## Agent actions (JSON object returned by `/act`)

```jsonc
{
  "action": "click|double_click|right_click|drag|scroll|type|key|hotkey|open_app|wait|done|next_step|ask|browser|annotate",
  "x": 0, "y": 0,            // normalized 0..1000 target (click types, drag start, scroll point)
  "x2": 0, "y2": 0,          // drag end (normalized)
  "text": "hello",           // type / ask question / label
  "key": "enter",            // key: enter, tab, esc, backspace, delete, space, up, down, left, right, a..z, 0..9, f1..f12
  "keys": ["cmd", "c"],      // hotkey (modifiers: cmd, ctrl, opt, shift)
  "direction": "down",       // scroll: up | down | left | right
  "amount": 5,               // scroll lines (1..50)
  "app": "Weather",          // open_app: app name for `open -a`
  "seconds": 1.0,            // wait (max 10)
  "command": "tabs.list",    // browser commands, see below
  "args": {},                // browser command args
  "say": "Short text shown to the user",
  "annotation": {            // optional drawing on screen (normalized 0..1000)
    "kind": "box|arrow|label|circle",
    "x": 0, "y": 0, "x2": 0, "y2": 0, "text": ""
  }
}
```

Notes:
- `annotate` is a non-action: draw and wait for the next step (used by teach-me mode).
- In teach-me mode (`mode: "teach"`), `/act` returns `annotate` or `ask` only. It must not click or type.
- `done` ends the task. `next_step` means the current plan step is already done on screen: the agent marks it done and moves to the next step (on the last step it finishes). `ask` pauses the task and shows `question` (`text`) to the user.

## Engine API (Python, port 47821)

`GET /health`
```json
{"ok": true, "version": "0.1.0",
 "hardware": {"arch": "x86_64", "apple_silicon": false, "ram_gb": 40, "chip": "Intel..."},
 "backend": {"name": "mock|llamacpp|ollama|mlx|cloud|none", "ready": true, "error": null}}
```

`GET /models` → 
```json
{"backend": {"name": "llamacpp", "ready": true, "error": null},
 "active": {"vision": "qwen3-vl-8b", "fast": "qwen3-vl-4b", "planner": "qwen3.5-4b", "stt": "whisper-small"},
 "catalog": [{"id": "qwen3-vl-8b", "name": "Qwen3-VL 8B", "kind": "vision|fast|planner|stt", "size_gb": 6.8,
              "installed": false, "recommended": true, "description": "...", "license": "Apache-2.0"}],
 "pull": {"id": null, "state": "idle|downloading|done|error", "progress": 0.0, "message": ""}}
```

`POST /models/pull` body `{"id": "qwen3-vl-8b"}` → starts background download. Poll `GET /models` for `pull`.
`POST /models/active` body `{"vision": "...", "fast": "...", "planner": "...", "stt": "..."}` → `{"ok": true, "active": {...}}`
`POST /models/unload` → `{"ok": true}`

`POST /plan` body `{"goal": "open notes and write hi", "history": ["..."]}` →
```json
{"summary": "Open Notes and type hi.", "steps": [{"id": 1, "title": "Open Notes"}, {"id": 2, "title": "Type hi"}]}
```
The planner always returns at least one step. If no planner model is ready, it returns one step: the goal. On Intel Macs with a local CPU backend (`ollama` or `llamacpp`), `/plan` returns an instant rule-based plan from the goal text instead of calling the model; set `SIDEKICK_LLM_PLAN=1` to force the model planner. Rust skips `/plan` entirely for a simple “open <app>” goal and for Apple Maps driving directions (see Fast paths below).

`POST /act` body:
```json
{"goal": "...", "step": "Open Notes", "mode": "act|teach",
 "screenshot_b64": "iVBOR...", "screen": {"w": 1280, "h": 800},
 "history": [{"action": "click", "say": "...", "result": "ok|fail"}],
 "last_annotation": null,
 "ui_text": "optional Accessibility element list"}
```
→ action object above. When `ui_text` is present, the engine uses the compact text-action prompt with no image (local text mode used on Intel Macs). The prompt keeps buttons, fields, tabs, links, and rows first and trims long static text to about 4200 characters. It tells the model to focus a text field before typing and to keep acting (not return `done` with “not found”) when the answer is not visible yet.

`POST /verify` body `{"goal": "...", "step": "...", "before_b64": "...", "after_b64": "...", "action": {...}}` →
`{"done": true, "reason": "Text now shows in the note."}`
If no verifier is ready, returns `{"done": true, "reason": "assumed"}`. Local backends (`ollama`, `llamacpp`, `mlx`) use a fast pixel-diff check instead of another vision call. In local text mode Rust does not call `/verify`: it compares the Accessibility element list before and after the action and only counts real element additions or changes as step progress, not a pure pixel change such as a map pan. Ollama downloads map `qwen3-vl-8b` / `qwen3-vl-4b` to the `-instruct` tags (the plain tags are slow thinking builds).

`POST /answer` body `{"goal": "...", "ui_text": "..."}` → `{"answer": "Yes, rain on Tuesday and Thursday."}`. Local text mode calls this for a final read/check step and for a final read step after scrolling. If the answer is not visible, the answer starts with `Not found:` and names the control that reveals it; Rust treats that answer as incomplete, adds it to history, and continues with the action loop instead of ending the task. Action-only plans end without a final `/answer` call.

`POST /risk` body `{"action": {...}, "goal": "..."}` → `{"risky": false, "reasons": []}` (Rust has its own rules too; this is a second check).

`POST /stt` multipart form: `audio` (one complete clip: webm/mp4/wav/ogg blob), field `final` ("1"/"0") → `{"text": "...", "final": true}`. Empty text is OK when the clip is silent. If no speech-to-text backend or no downloaded Whisper model is present, the engine returns `503 {"detail": "..."}` with a readable message (mock mode still returns empty text, 200).
`GET /stt/status` → `{"ready": true, "model": "small", "error": null}`. `ready` is false with a readable `error` when no speech-to-text package is installed or `models/whisper-small` has not been downloaded.

The engine loads the Whisper model from `~/Library/Application Support/Sidekick/models/whisper-small` (the folder downloaded by `/models/pull`). `bootstrap.py` installs the optional `requirements-stt.txt` packages; a failed install does not stop the base app.

### Text-to-speech (Kokoro)

`GET /tts/voices` → `{"voices": [{"id": "af_bella", "label": "Bella", "description": "American female, warm", "language": "en-us", "rate": 1.0}, ...], "default": "af_bella"}`. Exactly five built-in Kokoro voices are listed (no cloned voices): `af_bella` (Bella, American female, warm), `am_michael` (Michael, American male, calm), `bf_emma` (Emma, British female), `am_onyx` (Onyx, American male, deep), and `bm_george` (label `George (Jarvis-style)`, British male, formal, rate `0.9`).

`GET /tts/status` →
```json
{"ready": true, "loading": false, "mode": "kokoro|none|mock", "model": "kokoro-v1.0",
 "voices": ["af_bella", "am_michael", "bf_emma", "am_onyx", "bm_george"],
 "error": null, "progress": null, "max_text_chars": 4000}
```
`ready` is false when Kokoro is not installed, the model is downloading or loading, or loading failed. `loading` is true during the first-run download and while the model loads, with `error` text explaining the state (for example “Downloading the Kokoro voice model (first run only)…” or “Loading the Kokoro voice model…”). `voices` lists the available voice ids when ready, otherwise `[]`. `progress` is 0..1 while downloading, else `null`. Missing install reports `mode: "none"` with a readable `error` (the optional packages come from `requirements-tts.txt` via `bootstrap.py`).

`POST /tts` body `{"text": "...", "voice": "af_bella", "speed": 1.0}` → `200 audio/wav` (24 kHz mono 16-bit PCM). `voice` is optional and defaults to `af_bella`; `speed` is optional and is a multiplier from 0.5 to 2.0 on the voice's rate (`bm_george` has rate 0.9, so its default is 0.9).

- `400 {"detail": "..."}`: empty text, text that is not a string, unknown voice (for example `af_heart`), or a speed outside 0.5–2.0.
- `413 {"detail": "..."}`: text is longer than `max_text_chars` (4000).
- `503 {"detail": "..."}`: Kokoro is not installed, the model is still downloading/loading, or the model failed to load/synthesize. The app keeps working without speech.
- Response headers: `X-Sidekick-Voice`, `X-Sidekick-Speed`, `X-Sidekick-Chunks` (number of short text chunks), `X-Sidekick-Cache` (`hit|miss|mixed`), `X-Sidekick-Max-Text`.

Long text is split into short chunks (about 240 characters, at sentence, clause, then word boundaries), synthesized in order, and joined with a short silence into one WAV. Each chunk's WAV is cached in a 64-entry LRU cache keyed by voice, rate, and text, so repeated short lines (for example “Opening Spotify.”) are not synthesized again. Model files live at `~/Library/Application Support/Sidekick/models/kokoro/kokoro-v1.0.onnx` and `voices-v1.0.bin`; the engine downloads them once on first run only if missing (from the kokoro-onnx `model-files-v1.1` release). `bootstrap.py` installs `requirements-tts.txt` next to `requirements-stt.txt`; a failed install does not stop the app. Mock mode (`SIDEKICK_MOCK=1`) reports text-to-speech as unavailable with 503 on `/tts`; `/tts/voices` still lists the five voices.


`GET /` → `{"name": "sidekick-engine", "version": "0.1.0"}`

Mock mode: env `SIDEKICK_MOCK=1` makes `/act`, `/plan`, `/verify`, `/stt` work without models. Used by tests and on machines with no model installed. Real backends: `llamacpp` (GGUF via llama.cpp server), `ollama` (OpenAI-compatible local endpoint), `mlx` (Apple Silicon + mlx-vlm), `cloud` (OpenAI-compatible free-tier endpoint with user's key). Auto-pick in that order, fallback `mock` only when `SIDEKICK_ALLOW_MOCK=1`.

## Extension bridge (Rust, port 47820)

Chrome extension (MV3) polls; Rust holds a pending command map.

- `POST /extension/register` body `{"client": "chrome-extension", "version": "0.1.0"}` → `{"ok": true, "connection_id": "..."}`
- `GET /extension/poll?connection_id=...` → long-poll up to 15 s → `{"command": {"id": "...", "command": "tabs.list", "args": {}}} | {"command": null}`
- `POST /extension/result` body `{"id": "...", "ok": true, "data": {...}, "error": null}` → `{"ok": true}`

Browser commands:
- `tabs.list` → `{"tabs": [{"id": 1, "title": "...", "url": "...", "active": true, "windowId": 1}]}`
- `tabs.open {url}` → `{"tabId": 1}`
- `tabs.switch {tabId}` → `{"ok": true}`
- `tabs.navigate {tabId, url}` → `{"ok": true}`
- `tabs.read {tabId}` → `{"title": "...", "url": "...", "text": "..."}` (first 8000 chars of visible text)
- `tabs.close {tabId}` → `{"ok": true}`

`GET /extension/status` → `{"connected": true, "last_seen": "ISO"}`

## Tauri commands (frontend → Rust `invoke`)

| Command | Args | Returns |
|---|---|---|
| `get_state` | none | `AppState` (below) |
| `set_settings` | `{patch: object}` | `AppState` |
| `start_task` | `{goal: string, mode: "act" \| "teach"}` | `{task_id: string}` |
| `stop_task` | none | `{ok: true}` |
| `pause_task` | none | `{ok: true}` |
| `resume_task` | none | `{ok: true}` |
| `confirm_action` | `{id: string, approved: boolean}` | `{ok: true}` |
| `answer_question` | `{id: string, answer: string}` | `{ok: true}` |
| `set_teach_mode` | `{enabled: boolean}` | `{ok: true}` |
| `check_permissions` | none | `Permissions` |
| `open_permission_settings` | `{kind: "accessibility" \| "screen" \| "microphone"}` | `{ok: true}` — asks macOS natively first (adds Sidekick to the Settings list), then opens the right pane |
| `request_microphone` | none | `{ok: boolean, status: 0\|1\|2\|3}` — native AVFoundation prompt on first use (async; resolves when the user answers). It first stops any spoken reply so hold-to-talk does not record Sidekick |
| `repair_permission` | `{kind: "accessibility" \| "screen" \| "microphone"}` | `{ok: true, reset: boolean}` — `tccutil reset` for Sidekick's own entry, asks macOS again, opens the pane |
| `show_main` | none | `{ok: true}` — shows, unminimizes and focuses the main panel (short tap on the dock icon). Closing the panel hides it instead of destroying it |
| `bar_set_pill` | `{expanded: boolean}` | `{ok: true}` — widens the icon window to 200×164 for a pill, or shrinks it to 76×80. When `settings.hide_icon` is true, `expanded: false` hides the bar window and `expanded: true` shows it |
| `bar_drag_begin` | none | `{x: number, y: number}` — current logical top-left of the icon window |
| `bar_drag_to` | `{x: number, y: number}` | `{ok: true}` — moves the icon window (clamped to its monitor) |
| `bar_drag_end` | none | `{ok: true}` — saves the resting icon position in `settings.bar_x` and `settings.bar_y` |
| `capture_screen` | none | `{image_b64: string, width: number, height: number, screen_w: number, screen_h: number}` |
| `engine_ensure` | none | `{ok: boolean, error: string \| null}` |
| `engine_health` | none | engine health JSON |
| `models_get` | none | engine `/models` JSON |
| `models_pull` | `{id: string}` | engine `/models` JSON |
| `models_set_active` | `{patch: object}` | engine `/models` JSON |
| `stt_transcribe` | `{audio_b64: string, mime: string, final: boolean}` | `{text: string, final: boolean}`; errors (for example engine 503) reject so the bar shows a message |
| `stt_status` | none | `{"ready": boolean, "model": string \| null, "error": string \| null}` from engine `GET /stt/status`; the Voice settings pane uses it |
| `tts_status` | none | engine `GET /tts/status` JSON (`ready`, `loading`, `mode`, `model`, `voices`, `error`, `progress`, `max_text_chars`), using the engine auth token |
| `tts_voices` | none | engine `GET /tts/voices` JSON: the five voices with `id`, `label`, `description`, `language`, `rate`, plus `default` |
| `tts_speak` | `{text: string, voice?: string, speed?: number}` | Fetches chunks/WAV from engine `POST /tts` (with the engine auth token), plays with `afplay`, and returns `{ok: true, played: boolean, voice: string}`. A newer line or mute stops the old one (`{ok: true, stopped: true}`); errors reject with a readable message. `voice` defaults to `settings.tts_voice`. A manual call (Test voice) plays even when `tts_muted` is true |
| `check_update` | none | `UpdateInfo` |
| `install_update` | none | `{ok: boolean, message: string}` |
| `open_url` | `{url: string}` | `{ok: true}` |
| `parse_command`? | not needed | — |

`AppState`:
```jsonc
{
  "version": "0.1.0",
  "status": "idle|running|paused|waiting_confirm|waiting_answer|stopping",
  "teach_mode": false,
  "engine": {"running": true, "ready": true, "backend": "llamacpp", "error": null},
  "permissions": {"accessibility": true, "screen": true, "microphone": false},
  "extension": {"connected": false},
  "settings": {
    "always_on_top": true,
    "confirm_mode": "risky|all|never",
    "blocklist": ["1Password", "Keychain Access", "Passwords", "Terminal", "System Settings"],
    "panel_width": 430,
    "voice_enabled": true,
    "max_steps": 25,
    "fast_mode": false,
    "cloud": {"base_url": "", "api_key": "", "model": ""}
  },
  "update": {"available": false, "version": null, "url": null, "notes": ""}
}
```

`Permissions`: `{accessibility: boolean, screen: boolean, microphone: boolean}`

`UpdateInfo`: `{available: boolean, current: string, latest: string | null, url: string | null, notes: string | null, error: string | null}`

## Tauri events (Rust → frontend, `listen`)

`state-changed` → full `AppState`.

`task-event` → one of:
```jsonc
{"type": "plan", "task_id": "...", "summary": "...", "steps": [{"id": 1, "title": "...", "status": "pending|active|done|failed"}]}
{"type": "step", "task_id": "...", "step_id": 1, "title": "...", "status": "active|done|failed"}
{"type": "action", "task_id": "...", "step_id": 1, "action": {...}, "say": "..."}
{"type": "result", "task_id": "...", "step_id": 1, "ok": true, "detail": "..."}
{"type": "status", "task_id": "...", "status": "idle|running|paused|waiting_confirm|waiting_answer|stopping", "message": "..."}
{"type": "confirm", "task_id": "...", "id": "...", "action": {...}, "goal": "...", "risky": true, "reasons": ["delete"]}
{"type": "question", "task_id": "...", "id": "...", "question": "...", "goal": "..."}
{"type": "done", "task_id": "...", "ok": true, "summary": "..."}
{"type": "error", "message": "...", "task_id": "..."}
```

For the final read/answer step with a local model, the agent reads Accessibility text, scrolls through any visible scrollable area (up to 4 tries, 10 lines each) and merges new rows into the text sent to `/answer`, so answers use content below the fold. The answer prompt drops element coordinates and accepts up to 10,000 characters.

All agent events carry the `task_id` of the running task. `stop_task` and the emergency
shortcut emit `done` (`ok: false`, summary “Stopped.”) at once, clear the active task, and the
old agent loop stops (including any in-flight engine request) without emitting more events;
late events from a stopped task are discarded. `task-event` `status` events are serialized
with cancel so they cannot arrive after the stop `done` event.

`annotation` → `{"id": "a1", "kind": "box|arrow|label|circle", "x": 0, "y": 0, "x2": 0, "y2": 0, "text": "", "color": "accent", "ttl_ms": 6000, "screen": {"w": 1440, "h": 900}}`
`annotation-clear` → `{}`
`cursor` → `{"id": "c1", "x": 500, "y": 300, "x2": 500, "y2": 300, "kind": "click|double_click|right_click|drag|scroll|type|key|hotkey|annotate", "ttl_ms": 15000, "travel_ms": 520, "from_x": 250, "from_y": 180}` — Sidekick's own cursor: a classic mouse arrow pointer (white fill, dark outline, blue glow) whose tip sits on the target, with a small blue “Sidekick” pill label beside it (it flips near screen edges). The overlay glides it from its last point (or `from_x`/`from_y`, the user's pointer at the start) to the target over `travel_ms` along a gentle curve, then shows the click ripple. During pointer actions Rust hides the real macOS pointer, moves/clicks at the target, and warps the real pointer back to where the user left it before showing it again; only the Sidekick arrow is seen moving and clicking.
`cursor-clear` → `{}` (emitted with `annotation-clear` at task end, stop, and start)
`stt-partial` → `{"text": "...", "final": false}`
`tts-state` → `{"speaking": true, "text": "..."}` when a reply starts synthesizing/playing through `tts_speak`; `{"speaking": false, "text": "..."}` when it ends or stops, with an optional `error` when speech failed. The bar icon uses it for the speaking pulse. The reply text itself arrives in `task-event` first; the bar holds a short reply pill while `speaking` is true and starts its 9 s fade only after speaking ends.
`hotkey` → `{"name": "toggle|stop|talk"}` (sent when a global shortcut fires; the dock icon / main window react)
`hold-key` → `{"state": "down|up", "key": "cmd|opt|ctrl|shift"}` — sent when the hold-to-talk modifier key from `settings.hold_key` is held for 180 ms or released. The bar starts voice on `down` and stops/sends on `up`, the same as holding the icon. Shortcuts that hold another key or modifier at the same time are ignored.

## Global shortcuts

- Hold `Command` (default; or the key chosen in Settings → Voice → Hold key to talk) for 180 ms — talk, release to send (same as holding the icon; `off` disables it)
- `CmdOrCtrl+Shift+Space` — start or stop voice talk
- `CmdOrCtrl+Shift+Esc` — emergency stop (kills the task at once)

## Fast paths (Rust)

- A goal that is only “open <app>” / “launch <app>” skips `/plan` and `/act`. Rust opens the app with `open -a` (mapping user names to real app names: `Apple Maps` → `Maps`, `Apple Music` → `Music`, `System Preferences` → `System Settings`) and waits until it is frontmost. Confirm-all mode and the blocklist still apply. A plan step that starts with “Open <app>” uses the same direct path.
- A driving/route goal with a destination (for example “Open Apple Maps and show me how long it will take to drive to Miami from here” or “directions from X to Y”) skips `/plan` and `/act`. Rust opens `maps://?saddr=Current%20Location&daddr=Miami&dirflg=d` (or the named start) in Maps, waits up to 9 seconds for the route card, reads the driving duration and distance from Accessibility text, and returns one `done` summary. If the route card does not load, the normal read/act loop continues on the same two-step plan. Browser/web-map, walking, transit and cycling goals do not use this path.
- For simple open-app and Maps fast paths the `plan` task-event is emitted by Rust before any engine call. The same `action` and `result` task-events are emitted, so the UI and spoken updates match normal steps.
- In local text mode Rust compares Accessibility text before and after each action for step verification instead of calling `/verify`; a pure pixel change (for example a map pan) is not marked done. Before a `type` action, if no normal text field has focus, Rust clicks the visible text/search field first.

## Tauri window labels

- `main` — chat side panel (React route selected by `new URLSearchParams(location.search).get("win")` or window label)
- `bar` — floating Sidekick icon (frameless, transparent, always on top; 76×80 idle, 200×164 while a pill is shown). Drag to move (position saved in `settings.bar_x` / `bar_y`), hold (180 ms) to talk, release to send, short tap calls `show_main`. A small speaker/mute button sits on the icon's bottom-right corner and toggles `settings.tts_muted`; while speech plays the button pulses. A small pill under the icon shows “Listening…” with a stop button, the task step, notices, or “Mic off”. While a task runs, the pill shows the assistant's `say` line (or its `question`) above the true step count (`Working · 2/6`) with a stop button; when the task ends it shows the final summary under the icon for about 10 s, then it fades out (questions stay until answered or stopped). The same `say`, `question`, and final reply text is spoken by `tts_speak` unless muted; the pill holds the reply text while Sidekick speaks. Starting hold-to-talk (which calls `request_microphone`) stops current speech so the microphone does not record Sidekick. While a task runs, the icon plays a working animation (orbiting ring, logo pulse, sheen sweep). When `settings.hide_icon` is true, the bar window is hidden at idle and shown only while a request is active (hold-key/icon talk, task, reply fade, or a short notice/error); it hides again about 0.6 s after the reply clears. Clicking Sidekick in the Dock (RunEvent::Reopen) opens the main panel even when the icon is hidden.
- `overlay` — transparent click-through annotation and cursor layer over the main display (draws annotations plus Sidekick's classic arrow pointer cursor with its tip on the action point, a small “Sidekick” pill label, click ripple, and drag trail)

Tauri config URLs: `index.html?win=main`, `index.html?win=bar`, `index.html?win=overlay`.

Overlay coordinates: it is sized to the full main display in points; annotation normalized 0..1000 maps to `x / 1000 * displayW` px in CSS points.

## Extension (MV3) files

- `extension/manifest.json`, `background.js`, `options.html`, `options.js`, `icons/`
- First run: `POST /extension/register`, keep `connection_id`, then long-poll `GET /extension/poll`, run the command, `POST /extension/result`.
- Poll failures: back off (1s → 5s) and retry forever.
- Extension must only talk to `http://127.0.0.1:47820/*` (host_permissions).

## Storage

- App settings: `~/Library/Application Support/Sidekick/settings.json`
- Engine venv: `~/Library/Application Support/Sidekick/engine-venv`
- Models: `~/Library/Application Support/Sidekick/models/`
- Logs: `~/Library/Application Support/Sidekick/logs/`

---

# v0.2 add-on: model picker, cloud providers, Keychain key lists

This section replaces the old `settings.cloud` object. The old plain-file cloud key is
removed from `settings.json`. Keys live only in the macOS Keychain.

## Settings (new fields; sent in `AppState.settings`)

```jsonc
{
  // ... existing fields (always_on_top, confirm_mode, blocklist, panel_width,
  // voice_enabled, max_steps, fast_mode) stay ...
  "model_mode": "local",            // "local" | "cloud"
  "active_local": "qwen3-vl-8b",   // local vision model id (qwen3-vl-8b | qwen3-vl-4b | ...)
  "active_provider": "",           // "gemini" | "groq" | "openai" | "openrouter" | "custom" | ""
  "active_cloud_model": "",
  "cloud_ack": false,               // true after the user accepts the cloud data-sharing notice
  "cloud_keys": [                   // metadata only; NEVER the secret
    {"id": "uuid", "provider": "gemini", "name": "Gemini – work", "last4": "9f2a", "enabled": true, "created_at": "1767000000"}
  ],
  "cloud_tests": {                  // last live test per provider (optional entries)
    "gemini": {"ok": true, "message": "Key works. The model saw the test image (answered: red).", "kind": "ok", "latency_ms": 820, "vision": true}
  },
  "custom_cloud": {"base_url": "", "model": ""},  // for provider id "custom"
  "setup_done": false,               // true after the first-run setup slider is finished
  "hold_key": "cmd",                 // hold-to-talk modifier: "cmd" | "opt" | "ctrl" | "shift" | "off"
  "hide_icon": false,                // true hides the floating icon until a request is active
  "tts_voice": "af_bella",           // spoken reply voice: af_bella | am_michael | bf_emma | am_onyx | bm_george
  "tts_muted": false                 // true stops spoken replies; reply text still shows
}
```

- The main window shows the first-run setup slider (welcome, permissions, local model, ready)
  while `settings.setup_done` is `false`. Pressing **Start using Sidekick** sends
  `set_settings {patch: {setup_done: true}}`. The wizard is UI only; it calls the existing
  permission, model, and settings commands.
- `set_settings` (generic patch) accepts only: `always_on_top`, `confirm_mode`, `blocklist`,
  `panel_width`, `voice_enabled`, `max_steps`, `fast_mode`, `setup_done`, `hold_key`, `hide_icon`,
  `tts_voice`, `tts_muted`. All cloud/key/model fields are changed only through the dedicated
  commands below. An unknown `tts_voice` falls back to `af_bella`. Changing the voice or turning
  `tts_muted` on stops the current spoken reply.
- Secrets are stored in the macOS Keychain (generic password, service `app.sidekick.desktop.cloudkeys`,
  account = key `id`). Rust reads them on demand and sends enabled keys of the ACTIVE provider
  only to the local engine (`POST /cloud/config`). Never write a secret to settings.json, logs, or events.

## Engine: cloud providers API (port 47821)

`GET /cloud/providers` → `{"providers": [ProviderInfo]}`

```jsonc
{
  "id": "gemini",
  "label": "Google Gemini",
  "short": "Gemini",
  "key_url": "https://aistudio.google.com/apikey",
  "docs_url": "https://ai.google.dev/gemini-api/docs/computer-use",
  "base_url": "https://generativelanguage.googleapis.com/v1beta/openai",
  "models": [{"id": "gemini-3.8-flash", "label": "Gemini 3.8 Flash", "recommended": true}],
  "model_editable": true,
  "model_placeholder": "gemini-3.8-flash",
  "vision": {"images": true, "verified": "docs|live|unknown", "note": ""},
  "screen_control": {"supported": true, "how": "json_prompt|responses_tool|unknown", "note": ""},
  "free_tier": {"available": true, "note": ""},   // available may be false or null (unknown)
  "data_warning": "",
  "quota_scope": "project|account|unknown",
  "quota_note": "",
  "custom": false
}
```

`POST /cloud/config` body:
```jsonc
{"active": true, "provider": "gemini", "model": "gemini-3.8-flash",
 "keys": [{"id": "uuid", "name": "Gemini – work", "key": "secret"}],  // enabled keys, in fallback order
 "base_url": ""}   // only used for provider "custom"
```
→ `{"ok": true, "backend": {"name": "cloud", "ready": true, "error": null}}`
When `active` is true and keys exist, the cloud backend is used for `/act`, `/plan`, `/verify`
even if a local model is ready. When `active` is false, the engine picks the local backends
as before. Engine keeps keys in memory only; never logs or saves them.

`POST /cloud/test` body `{"provider": "gemini", "base_url": "", "model": "gemini-3.8-flash", "key": "secret"}`
(empty model = provider's recommended model) →
`{"ok": true, "vision": true, "kind": "ok|auth|quota|rate_limit|network|bad_request|not_found|server|wrong_answer|unknown", "latency_ms": 820, "message": "Key works. The model saw the test image (answered: red)."}`
Sends one tiny test image (solid red) asking for its color, to check key + model + image input.

`POST /cloud/models` body `{"provider": "openai", "base_url": "", "model": "", "key": "secret"}`
→ `{"ok": true, "models": ["model-id", ...], "message": ""}` (calls the provider's `/models` endpoint).

### Key fallback and notes

Cloud requests try enabled keys in order. On quota / rate limit / invalid key / server error /
network error, the engine tries the next key. An HTTP 400 body that names an invalid/expired key
counts as an invalid key and retries. Other 400/404 errors (bad request, unknown model) do not retry.

When a fallback happened, the response of `/plan`, `/act`, or `/verify` gets an extra field:
```json
"note": "Gemini key 1 hit its limit, using key 2."
```
(Format: key `i` and key `j` are 1-based positions in the provider's key list, including keys
that are turned off. Rust sends a `label` such as `"key 2"` with each key. Other reasons:
`failed: invalid key`, `failed: server error`, `failed: no answer`.)
When all keys fail, the note says `All N <Short> keys failed.` with details.
Rust turns `note` into the Tauri event `task-event` `{"type": "note", "text": "..."}`.

## Tauri commands (new)

Tauri v2 maps snake_case Rust args to camelCase JS keys. All new commands use single-word args
except `cloud_custom_set`, which takes `base_url` (its Rust command sets `rename_all = "snake_case"`).

| Command | Args | Returns |
|---|---|---|
| `cloud_providers` | none | `{"providers": [ProviderInfo]}` (proxied from the engine) |
| `cloud_keys_add` | `{provider: string, name: string, key: string}` | `{"state": AppState, "quota_note": string \| null}` — stores the key in the Keychain; when adding a 2nd+ key for a provider whose `quota_note` is non-empty, `quota_note` repeats it |
| `cloud_keys_update` | `{id: string, patch: {name?: string, enabled?: boolean}}` | `AppState` |
| `cloud_keys_remove` | `{id: string}` | `AppState` — deletes the key from the Keychain |
| `cloud_keys_reorder` | `{provider: string, ids: [string]}` | `AppState` — ids are all key ids of that provider in the new order |
| `cloud_keys_test` | `{id: string, model?: string}` | `CloudTestResult` — live test with that key; result is saved in `settings.cloud_tests[provider]` |
| `cloud_models_fetch` | `{provider: string}` | `{"ok": boolean, "models": [string], "message": string}` — uses the first enabled key of the provider |
| `cloud_custom_set` | `{base_url: string, model: string}` | `AppState` |
| `select_model` | `{mode: "local"\|"cloud", local?: string, provider?: string, model?: string, acknowledge?: boolean}` | `AppState` — switches the active model. Cloud mode needs at least one enabled key for the provider and `cloud_ack` (or `acknowledge: true`, which sets `cloud_ack`). Returns an error string when not allowed. |

`CloudTestResult` = `{"ok": boolean, "vision": boolean, "kind": string, "latency_ms": number, "message": string}`.

`AppState` also gets `"engine"` updated by the monitor loop as before (`backend` becomes `"cloud"`
when cloud is active).

## Provider catalog notes (docs checked Dec 28, 2026)

| id | label | base_url | free tier | notes |
|---|---|---|---|---|
| `gemini` | Google Gemini | `https://generativelanguage.googleapis.com/v1beta/openai` | yes, per Google project; free-tier data may improve Google products | models: gemini-3.8-flash (recommended), gemini-3.6-flash, gemini-3.5-flash-lite, gemini-3.1-flash-lite |
| `groq` | Groq | `https://api.groq.com/openai/v1` | yes, small limits | model: qwen/qwen3.8-27b (vision, up to 3 images per request) |
| `openai` | OpenAI (API key) | `https://api.openai.com/v1` | no free API tier; needs paid credits; ChatGPT/Codex subscriptions are not API keys | models: fetched from the account (empty static list); docs show image input and a computer-use tool in the Responses API; Sidekick uses Chat Completions + JSON prompt, so Test key is required |
| `openrouter` | OpenRouter | `https://openrouter.ai/api/v1` | yes, free vision models with small daily limits | models: nvidia/nemotron-3.5-super-vl:free (recommended), google/gemma-4-31b-it:free, google/gemma-4-26b-a4b-it:free, nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free, particle-ai/particle-1:free |
| `custom` | Other (OpenAI-compatible) | user enters | depends on service | user enters base URL and model; run Test key |

Gemini `data_warning` (exact text):
`Warning: on the free tier, Google may use your prompts and screen images to improve its products. That matters because the images are your screen.`

Gemini `quota_note` (exact text):
`Gemini free limits are counted per Google project. Two keys from the same project share one limit, so backups will not add quota. To get more free use, each key needs its own project in Google AI Studio.`

## Task events (new type)

`task-event` `{"type": "note", "text": "Gemini key 1 hit its limit, using key 2."}` — shown as a small note line in the chat thread.
