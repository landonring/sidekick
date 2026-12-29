# Sidekick architecture

Sidekick is three processes and one optional browser extension. Everything stays on `127.0.0.1`.

```
┌──────────────────────────── Sidekick.app (Tauri v2) ─────────────────────────────┐
│  Frontend (TypeScript + React)        Rust backend (Tauri commands)            │
│  ┌───────────────────────────┐       ┌───────────────────────────────────────┐  │
│  │ Floating Sidekick icon    │◄─────►│ Screen capture (screencapture)        │  │
│  │ Chat side panel           │  IPC  │ Input control (CGEvent)               │  │
│  │ Plan view, task log       │       │ Permissions checks                    │  │
│  │ Settings, model manager   │       │ Overlay window (transparent, top)     │  │
│  │ Update button             │       │ Global hotkeys, kill switch           │  │
│  └───────────────────────────┘       │ Risk gate + confirm flow              │  │
│                                      │ Agent loop (Rust)                     │  │
│                                      │ Extension bridge (HTTP, 47820)        │  │
│                                      └──────────────┬────────────────────────┘  │
└─────────────────────────────────────────────────────┼───────────────────────────┘
                                                      │ local HTTP (127.0.0.1:47821)
                                       ┌──────────────▼────────────────────────┐
                                       │ Python engine (FastAPI)               │
                                       │  /plan /act /verify /risk /stt /tts   │
                                       │  /models /health                      │
                                       │  Backends: llama.cpp, Ollama, MLX,    │
                                       │  user cloud key, mock; Kokoro TTS     │
                                       └───────────────────────────────────────┘
```

## Process and data flow of one task

1. **Start.** The user types or speaks a goal in the UI. The UI calls `start_task {goal, mode}`.
2. **Plan.** For a few common goals Rust skips the planner model: a simple “open <app>” goal gets one direct step, and a driving-directions goal gets the Apple Maps route steps. Other goals call engine `POST /plan`. On Intel Macs with a local CPU backend the engine returns an instant rule-based plan (`prompts.quick_plan`); Apple Silicon and cloud backends use the model planner. Rust emits a `plan` task-event and marks step 1 active.
3. **Observe.** Rust takes a screenshot of the main display (to a temp file, never kept), reads its size, and keeps the image in memory only. On Intel local text mode, Rust also reads the frontmost app through Accessibility as text and sends that instead of the image.
4. **Decide.** Rust calls engine `POST /act` with the step, the screenshot or screen text, recent history and mode (`act` or `teach`). The engine prompts the model and returns one action object with normalized `0..1000` coordinates. Text-action prompts keep controls first and trim long static text for faster CPU prefill.
5. **Risk gate (Rust).** Rules check the action's own words (quoted names are ignored) and only strong task words, plus settings: risky commands, risky text or keys, blocklisted target app, password fields, `confirm_mode`. A task like “play the bre install playlist” does not confirm routine clicks or typing. The optional engine `POST /risk` adds a second check. If the action needs approval, Rust emits a `confirm` event and waits for `confirm_action {id, approved}`. If the user answers no, the loop replans or asks.
6. **Execute (Rust).** Rust maps normalized coordinates to screen points, then sends CGEvent mouse or keyboard events. For pointer actions it hides the real pointer, glides Sidekick's arrow cursor to the target, waits for it to arrive, clicks, then warps the real pointer back where it was. Before typing in text mode, if no text field has keyboard focus, Rust clicks the visible text/search field first. Browser actions go to the Chrome extension bridge and fall back to screen control if no extension is connected. `annotate` draws on the overlay instead of acting. If the model marks a step already done it returns `next_step`, and repeated clicks on the same spot are skipped.
7. **Verify.** In local text mode Rust reads Accessibility text again after the action and only counts a real element change (new rows, a changed field value) as step progress. Panning a map or zooming without a UI change does not count, so the agent corrects a wrong click instead of moving on. Other modes take a second screenshot and call `POST /verify`. On `done: true` the step ends; on failure the loop retries up to a small limit, then asks the user.
8. **Finish or keep going.** If the final read answer says the information is missing, is not visible, or tells the user to use a control (for example “Not found: click the Directions button”), Rust does not accept it as the end. It adds that note to history and lets the action loop click the visible control. An action-only plan ends without an extra answer-model call.
8. **Repeat / finish.** Steps run in order until `done`, `max_steps`, a stop shortcut, or an error. Rust emits `done` or `error`.

Every step is interruptible: `stop_task` and the global `Cmd+Shift+Esc` shortcut set a stop flag, cancel pending waits, clear annotations and go back to `idle`.

## Fast paths and speed

- **Open app.** A goal that is only “open <app>” / “launch <app>” skips `/plan` and `/act`. Rust opens the app directly with `open -a`, using real macOS app names (`Apple Maps` → `Maps`, `Apple Music` → `Music`, `System Preferences` → `System Settings`). It polls until the app is frontmost instead of sleeping a fixed time. A plan step that starts with “Open <app>” also runs this way.
- **Apple Maps directions.** A goal such as “Open Apple Maps and show me how long it will take to drive to Miami from here” skips `/plan` and `/act`. Rust opens `maps://?saddr=…&daddr=…&dirflg=d` in Maps, waits for the route card, reads the driving duration and distance from Accessibility text, and returns the answer. If the route card does not load in time, the normal read/act loop takes over with the same goal.
- **Local Intel speed.** Text mode sends trimmed Accessibility text instead of images, checks steps with Accessibility diffs instead of pixel diffs, and uses the instant rule-based plan on CPU backends. Action-only tasks do not make a final summary-model call.
- **Cursor.** The overlay draws a classic arrow pointer (white fill, dark outline, blue glow) with its tip exactly on the action point, plus a small “Sidekick” pill beside it, a click ring, and a drag trail. The real macOS pointer is hidden only while the action runs, then restored to where the user left it.

## Teach-me mode

The UI starts a task with `mode: "teach"`. Rust calls `/act` with `mode: "teach"`. The engine returns only `annotate` and `ask` actions. Rust forwards the annotation to the overlay window (`annotation` event) and never generates input events or browser commands. The user advances the lesson by asking again or resuming.

## Engine backends

`engine/` picks a backend at startup:

| Backend | How it runs | Notes |
|---|---|---|
| `llamacpp` | Talks to a local `llama-server` (1280px image, JSON prompt) | GGUF models. Works on Intel and Apple Silicon. |
| `ollama` | Talks to Ollama's OpenAI-compatible endpoint on `127.0.0.1:11434` | Only vision-capable models. |
| `mlx` | In-process with `mlx-vlm` | Apple Silicon only. Fastest. |
| `cloud` | OpenAI-compatible HTTPS endpoint for the chosen provider (Gemini, Groq, OpenAI, OpenRouter, or a custom HTTPS base URL) | Optional. Needs the user's own key. Keys stay in memory. Tries enabled keys in order and notes each fallback. |
| `mock` | Deterministic canned actions | Only with `SIDEKICK_MOCK=1` or `SIDEKICK_ALLOW_MOCK=1`. Used by tests. |

Model runners are started and stopped on demand and unloaded after idle time. Downloads come from Hugging Face into `~/Library/Application Support/Sidekick/models/` with progress. When no `llama-server` binary is installed but Ollama is running, the Download button for a vision model pulls that model through Ollama (`/api/pull`, tags `qwen3-vl:8b` and `qwen3-vl:4b`), and installed checks also ask Ollama (`/api/tags`). The Ollama backend honors the picked local vision model when that tag is installed.

## Model picker, cloud providers and Keychain keys

- `engine/cloud.py` holds the provider catalog (label, key page, base URL, model list, vision and screen-control facts, free-tier note, the Gemini free-tier data warning, and the Gemini per-project quota note). The UI reads it from `GET /cloud/providers`; it is not copied into the frontend.
- The user picks a local model or a cloud model in **Settings → Models**. `select_model` saves the choice. For a cloud model it requires an accepted notice (`cloud_ack`) and at least one enabled key. The Rust backend then calls `POST /cloud/config` on the engine.
- Keys live in the macOS Keychain (`security-framework`, service `app.sidekick.desktop.cloudkeys`, account = key id). `settings.json` keeps only metadata: id, provider, name, last 4 characters, enabled, created at. Secret keys never go to settings, logs, or task events.
- Each provider has an ordered key list. `cloud_keys_add`, `cloud_keys_update`, `cloud_keys_remove`, and `cloud_keys_reorder` change the list. Removing a key deletes it from the Keychain. Turning off or removing the last enabled key of the active provider switches the app back to local mode. Adding a second Gemini key returns the Google-project quota note.
- On every change, Rust sends the active provider, model, base URL (custom only), and the enabled keys in order to the engine. The engine keeps them in memory only. In local mode it sends `active: false` and nothing leaves the Mac.
- `CloudMultiBackend` in `engine/cloud.py` tries keys in list order. Retryable failures (auth, quota, rate limit, server, network, unknown) move to the next key; bad-request errors do not. The engine adds a `note` field to `/plan`, `/act`, and `/verify` replies; Rust forwards it as a `note` task event and the UI shows it in the task log.
- `POST /cloud/test` sends a tiny 32×32 generated test image to check that a key works and can see images. `POST /cloud/models` lists models live for providers with editable lists (OpenAI and custom).
- A one-time migration moves a legacy `settings.json` `cloud.api_key` into the Keychain as a `custom` key and removes the old `cloud` block from `engine-settings.json` and `settings.json`.

The engine requires the header `X-Sidekick-Token` on every request. The Rust app generates a random token at launch and passes it to the engine through the `SIDEKICK_TOKEN` environment variable.

Engine lifecycle: the engine PID is saved in `~/Library/Application Support/Sidekick/logs/engine.pid`. On quit (`RunEvent::Exit`) Rust kills the engine, so no orphan keeps port 47821. At app start, before any window loads, and again before a new engine starts, Rust checks any process already listening on 47821: a leftover Sidekick engine (from a crash, force quit, or older build) is killed and the new engine starts with the current token. Only Sidekick's own engine command is killed; another app on that port stops startup with a message. The monitor loop also marks a dead engine as stopped after two failed health checks, so **Start engine** can start a fresh one. After `/health` answers, Rust also checks an authenticated request (`GET /cloud/providers`); a 401 stops the engine and shows a clear error instead of accepting an old engine with a stale token. If a non-Sidekick app holds port 47821, startup stops with a message.

## First-run setup

- `app/src/components/SetupWizard.tsx` shows four slides in the main window (welcome, permissions, local model, ready) until `settings.setup_done` is true. `Continue` / `Back` move the slider; the permissions slide uses the native `open_permission_settings`, `repair_permission`, and `check_permissions` commands; the model slide uses `models_get`, `models_pull`, `select_model`, and `engine_ensure`. Finishing sends `set_settings {setup_done: true}`.
- Browser previews can open `index.html?win=main&setup=1` to show the wizard with demo data.
- All React hooks in `SettingsPanel` are declared before its `if (!open) return null` early return. Hooks after that point made the whole app render blank when Settings opened.

## Dock icon and permissions

- The window with label `bar` holds the floating Sidekick icon. It is 76×80 while idle and widens to 200×120 around the icon only while a pill is shown (`bar_set_pill`), so idle transparent space does not block clicks. The user can drag it (`bar_drag_begin` / `bar_drag_to` / `bar_drag_end`; Rust moves the window from pointer movement), hold it for 180 ms to start voice recording (release to send), or short-tap it to open the main panel (`show_main`). Pointer drift after hold-to-talk starts does not drag. The resting position is saved in `settings.bar_x` / `bar_y` and restored on launch, clamped to the screen. Closing the main window hides it instead of destroying it, so the icon can reopen it.
- Permissions are checked natively in Rust (`app/src-tauri/src/capture.rs`): `AXIsProcessTrusted` for Accessibility, `CGPreflightScreenCaptureAccess` for Screen Recording, and `+[AVCaptureDevice authorizationStatusForMediaType:]` for Microphone. The microphone status is for Sidekick itself, not for a helper process.
- Opening or using a permission asks macOS natively so Sidekick appears in the System Settings lists: `AXIsProcessTrustedWithOptions` (prompt), `CGRequestScreenCaptureAccess`, and `+[AVCaptureDevice requestAccessForMediaType:completionHandler:]`. The microphone prompt needs `NSMicrophoneUsageDescription` in `app/src-tauri/Info.plist`, which Tauri merges into the app. `app/src-tauri/Entitlements.plist` adds `com.apple.security.device.audio-input`, which WKWebView `getUserMedia` needs on macOS 15 even without the sandbox.
- `repair_permission` runs `tccutil reset <service> app.sidekick.desktop` for Sidekick's own entry, then asks again and opens the right Settings pane. This fixes a stale entry after an app update where the switch shows On but the app still sees Off.
- The built app is ad-hoc signed (`signingIdentity: "-"`) so macOS can track it by bundle id. There is still no Apple Developer signature or notarization.

## Hold-to-talk voice

- Holding the floating icon for 180 ms starts `MediaRecorder` and opens the microphone through the native `request_microphone` command. The bar shows a “Listening…” pill while the button is held.
- Release stops the recording and sends the whole clip (one file, not chunks) to `stt_transcribe`, which posts it to the engine `POST /stt`. The bar pill shows “Turning speech into words…”. The engine loads the local Whisper model from `models/whisper-small` with `faster-whisper` (installed from `requirements-stt.txt` by `bootstrap.py`; `av` is pinned below 17 for compatibility). The audio is deleted after the request.
- On success the bar window broadcasts `voice-transcript` with the text. The main window appends the text to the message box and starts the task at once, even when the panel is hidden. If a task is already running, the words wait in the message box. If speech-to-text is not ready, the clip is silent, or starting the task fails (for example a missing permission), the bar shows a short error notice instead of doing nothing. Voice errors do not hide task progress.
- **Settings → Voice** asks the engine for `GET /stt/status` through the `stt_status` command, so it reports the real state: packages installed, model downloaded, or the exact error. `bootstrap.py` uses short pip retry/timeout flags for the optional speech-to-text install and skips retries for 10 minutes after a failure, so an offline Mac does not stall engine start.

## Spoken replies (Kokoro TTS)

- **Engine.** `engine/tts.py` runs Kokoro v1.0 through `kokoro-onnx` on the CPU (Apache 2.0 model, no GPU). `bootstrap.py` installs the optional packages from `engine/requirements-tts.txt` on the next launch, next to the speech-to-text install, and never fails the app if the pip step fails. The engine stores `kokoro-v1.0.onnx` and `voices-v1.0.bin` in `~/Library/Application Support/Sidekick/models/kokoro` and downloads them once, only if missing, in a background thread on first run.
- **Five voices only.** `GET /tts/voices` returns Bella (`af_bella`), Michael (`am_michael`), Emma (`bf_emma`), Onyx (`am_onyx`), and George (`bm_george`, labelled “Jarvis-style”, rate 0.9). It uses only these built-in Kokoro voices and the rate setting; no voice cloning and no real actor voice.
- **Chunks and cache.** `POST /tts` accepts JSON `{text, voice?, speed?}` up to 4000 characters and returns `audio/wav` (24 kHz mono 16-bit). `split_text_chunks` breaks long text into short chunks (about 240 characters, at sentence, clause, then word boundaries); the engine synthesizes them in order with a short pause between chunks and joins them into one WAV. Each chunk's WAV is kept in a small LRU cache keyed by voice, rate, and text, so repeated short lines such as “Opening Spotify.” are not synthesized again. `speed` is an optional 0.5–2.0 multiplier on the voice's normal rate.
- **Status and errors.** `GET /tts/status` reports `ready`, `loading`, `mode`, `model`, `voices`, `progress`, `max_text_chars`, and a readable `error` (missing install, downloading, loading, or load failure). Model files that are empty or clearly too small (cut-off download) are treated as missing and downloaded again; corrupt files fail softly when the model loads, and status then reports the load error. `POST /tts` returns 400 for an unknown voice or bad speed, 413 for text that is too long, and 503 when Kokoro is missing, downloading, loading, or fails to load. Mock mode reports text-to-speech as unavailable; the rest of the app is unaffected.
- **Rust playback.** `app/src-tauri/src/tts.rs` watches `task-event` after `emit_task` has sent the event, so the bar already shows the reply text, and speaks the same lines the bar icon shows: action `say` lines, `question` text, and the final `done` reply. It uses the same engine token to POST `/tts`, saves the WAV to a temp file, and plays it with `/usr/bin/afplay`. `tts-state` turns speaking on when synthesis starts and off when audio ends or stops; the bar keeps a short reply visible while Sidekick speaks, then starts its fade after speech ends. A newer line, a stop, mute, voice change, a new plan, or starting hold-to-talk (the mic must not record Sidekick) stops the old playback at once. Speech is fire-and-forget, so it never blocks the agent. Errors fail softly: manual Test voice shows the error in Settings, and automatic speech shows a short “Voice unavailable” bar notice (throttled) and keeps working without sound. `tts_status`, `tts_voices`, and `tts_speak` are the Tauri commands; `tts_speak` plays even when automatic replies are muted (used by Test voice).
- **Settings and icon.** `settings.json` stores `tts_voice` (one of the five ids, default `af_bella`; an invalid saved id falls back to `af_bella` on load) and `tts_muted` (default false). **Settings → Voice** has a mute switch, the five-voice picker with labels and descriptions, a truthful status line (ready, missing install, loading with progress, or error), **Test voice**, and **Check again**; its status polls while loading. The bar window shows the reply text while speaking, and its floating icon now has a small speaker/mute button (and a speaking pulse that covers synthesis and playback) that toggles `tts_muted`. The mute button mirrors the same setting as Settings.

## Extension bridge

Rust runs a small HTTP server on `127.0.0.1:47820`, separate from the engine. The Chrome extension registers, then long-polls for commands (`tabs.list`, `tabs.open`, `tabs.switch`, `tabs.navigate`, `tabs.read`, `tabs.close`) and posts results. It only accepts those fixed commands and only `http`/`https` URLs. The extension has no other network permission.

## Security boundaries

- The engine and the bridge listen only on loopback.
- The engine needs the per-launch token. The bridge is loopback-only and uses long-poll command IDs; it accepts no shell commands, only the fixed browser commands above.
- The Rust agent loop enforces the risk gate and stop flag. The engine cannot click or type by itself; it only returns JSON actions, and Rust decides whether to run them.
- The UI has no direct input-control ability. It only calls Tauri commands.
- Screenshots and recorded audio stay in memory. Spoken reply WAVs are written to a temp file only for `afplay` and deleted right after playback. Kokoro runs locally; reply text is not sent to any text-to-speech service. See [PRIVACY.md](PRIVACY.md).

## Distribution

`.github/workflows/release.yml` builds unsigned artifacts on Apple Silicon and Intel runners when a `v*` tag is pushed, then attaches them to a GitHub Release. `install.sh` and the in-app **Update** button read from GitHub Releases. There is no Sidekick server.

## Where to look

| Need | Path |
|---|---|
| Shared API, events, commands | `docs/CONTRACTS.md` |
| Agent loop, input, capture, bridge | `app/src-tauri/src/` |
| UI (dock icon, panel, overlay) | `app/src/` |
| Engine endpoints and backends | `engine/` |
| Chrome extension | `extension/` |
| Installer and packaging | `install.sh`, `scripts/`, `.github/workflows/` |
