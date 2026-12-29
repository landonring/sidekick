<p align="center">
  <img src="app/src-tauri/icons/icon.png" alt="Sidekick app icon" width="128">
</p>

<h1 align="center">Sidekick</h1>

<p align="center">
  <a href="https://github.com/landonring/sidekick/releases/latest"><img alt="Download the latest release" src="https://img.shields.io/github/v/release/landonring/sidekick?style=for-the-badge&color=2ea44f"></a>
  <img alt="macOS 13 or later" src="https://img.shields.io/badge/macOS-13%2B-1f6feb?style=for-the-badge">
  <img alt="Intel and Apple Silicon" src="https://img.shields.io/badge/Intel_%2B_Apple_Silicon-8b949e?style=for-the-badge">
  <img alt="Local-first" src="https://img.shields.io/badge/local-first-0f766e?style=for-the-badge">
  <img alt="MIT License" src="https://img.shields.io/badge/license-MIT-3ddc97?style=for-the-badge">
</p>

<p align="center">
  <b>A free, open-source computer-use agent for macOS.</b><br>
  You tell it what to do, by typing or by speaking. It sees your screen, then clicks, types and scrolls for you, while you watch and steer.
</p>

<p align="center">
  <img src="docs/screenshots/hero.png" alt="Sidekick demo banner: a chat panel with a plan to open Notes and type a short note, on a dark gradient background" width="860">
</p>

Sidekick is MIT licensed. It is local-first: the AI models run on your Mac. No account. No subscription. No paid API. It is not made by or connected to OpenAI.

> **Status:** v0.1.0, first MVP. Core control works, and some features depend on which local model you have. See [Limits](#limits) before you rely on it.

## What Sidekick does

- **Sees your screen.** With your permission, it takes screenshots of your main display while it works.
- **Acts on your apps.** It clicks, double-clicks, right-clicks, drags, scrolls, types text and presses keys.
- **Plans tasks.** It breaks a request into steps and shows the plan before it starts.
- **Runs the loop.** See → decide → act → check → next step. You can pause, resume, stop, or take over. While it acts, a real arrow cursor points at the target.
- **Fast paths.** Common requests skip the slow model. Opening an app happens at once. Driving directions open directly in Apple Maps, and Sidekick reads the route time from the route card. On Intel Macs, Sidekick also builds the step plan locally and reads screen text through Accessibility, so it does not wait for slow screenshot or planning passes.
- **Model picker.** Pick a local model or a cloud model at any time in **Settings → Models**. Local models that are not on your Mac show a **Download** button. No terminal needed.
- **Voice control.** Hold the floating Sidekick icon to talk. Release to send: Sidekick turns your speech into text on your Mac and starts the task right away. It uses a local Whisper model. You can interrupt and redirect it mid-task.
- **Spoken replies.** Sidekick reads its replies and short task updates aloud with Kokoro, a local text-to-speech model. Pick one of five built-in voices, test it, or mute it in **Settings → Voice**. The floating icon shows the same reply text while it speaks and has a small speaker/mute button.
- **Teach-me mode.** It does not act. It marks the next place to click on your screen and tells you what to do.
- **On-screen marks.** It draws boxes, circles, arrows and labels over your apps to explain a step. During actions, the real pointer is hidden and a Sidekick arrow pointer with a small “Sidekick” label shows where it will click. A ring marks the click point.
- **Browser tabs.** With the optional Chrome extension, it can list, open, switch, read and close tabs. Without it, it controls Chrome like any other app.
- **Safety gate.** Risky actions need your OK. Safe actions run on their own.

## Screenshots

All images on this page use Sidekick's built-in demo mode, on a made-up desktop. They show no real screen.

**Chat panel.** Ask in plain words. Sidekick shows its plan, then marks each step as it runs.

<p align="center">
  <img src="docs/screenshots/chat-panel.png" alt="Sidekick demo chat panel with a plan to open Notes, create a new note and type a short note" width="380">
</p>

**Floating icon.** Hold it to talk. While a task runs, the pill shows the current step and a stop button. When it ends, it shows the result.

| Listening | Working | Done |
|---|---|---|
| <img src="docs/screenshots/bar-listening.png" alt="Listening pill under the Sidekick icon with a stop button" width="210"> | <img src="docs/screenshots/bar-working.png" alt="Working 2/3 pill under the Sidekick icon with a stop button" width="210"> | <img src="docs/screenshots/bar-done.png" alt="Sidekick reply pill under the icon: Opened Notes and typed the note. Notes saves it automatically." width="210"> |

## Install (one command)

Open Terminal and run:

```sh
curl -fsSL https://raw.githubusercontent.com/landonring/sidekick/main/install.sh | sh
```

The script downloads the latest release for your Mac (Apple Silicon or Intel), installs `Sidekick.app` to `/Applications`, and opens it.

**About macOS warnings.** Sidekick has no paid Apple Developer account, so the app is unsigned and not notarized. macOS may warn you the first time. The installer removes the quarantine flag. If you download the app by hand instead, right-click `Sidekick.app` and choose **Open** the first time. The source code is public and MIT licensed, so you can read every line and build it yourself.

After launch, Sidekick asks for permissions (see [Permissions](#permissions)). Then it downloads the AI models it needs (one time, several GB).

## Requirements

- macOS 13 or later. Apple Silicon or Intel.
- 16 GB RAM recommended for the 8B model. 4B models work better on 8 GB.
- 5–8 GB of free disk space for models.
- Internet once, to download the models. After that, it works offline.
- Python 3.9 or later (Sidekick sets up its own engine environment in `~/Library/Application Support/Sidekick`).
- Google Chrome, only if you want the optional browser-tab extension.

On an Intel Mac, local vision models are slower. Speed depends on your CPU and memory.

## Models

| Role | Model | Size | Notes |
|---|---|---|---|
| Vision (primary) | Qwen3-VL 8B Instruct | about 6.8 GB | Best click accuracy on normal Mac apps |
| Vision (fast) | Qwen3-VL 4B Instruct | about 3.5–4 GB | About 2× faster, close accuracy |
| Planner | Qwen 3.5 4B Instruct | about 3.3 GB | Splits a request into steps |
| Speech-to-text | Whisper Small | about 0.5–1 GB | Local voice input (optional) |
| Text-to-speech | Kokoro 82M (v1.0 ONNX) | about 335 MB | Local spoken replies, five built-in voices (optional) |

All models are open-weight. They run through one of these local backends, picked automatically:

1. **llama.cpp** (`llama-server`) with GGUF models. Works on Apple Silicon and Intel.
2. **Ollama** at `http://127.0.0.1:11434`. Works on Apple Silicon and Intel.
3. **MLX** with `mlx-vlm` on Apple Silicon. Fastest on M-series chips.
4. **Mock** only in development or tests (`SIDEKICK_MOCK=1`).

### Model picker

Open **Settings → Models** (or click the model badge in the header). The picker lists local models and cloud APIs together. You can switch at any time.

- **Local:** Qwen3-VL-8B (best accuracy), Qwen3-VL-4B (faster), and the planner model. If a model is not on your Mac, the app shows a **Download** button and fetches it. No terminal needed. If Ollama is running and no `llama-server` is installed, the Download button pulls the model through Ollama (for example `qwen3-vl:8b`), and models already in Ollama show as installed.
- **Cloud:** the provider list below. Local mode sends nothing to the cloud.

### Spoken replies (text-to-speech)

Spoken replies use **Kokoro** (Apache 2.0, model v1.0) through `kokoro-onnx`. It runs fast on the CPU, so no GPU is needed. Only five built-in Kokoro voices are offered; no voice cloning is used and no real actor's voice is copied:

| Voice | Kokoro id | Tone |
|---|---|---|
| Bella | `af_bella` | American female, warm |
| Michael | `am_michael` | American male, calm |
| Emma | `bf_emma` | British female |
| Onyx | `am_onyx` | American male, deep |
| George (Jarvis-style) | `bm_george` | British male, formal; slowed to rate 0.9 for a calm, formal Jarvis-style tone |

The optional packages from `engine/requirements-tts.txt` install automatically on the next app launch. The model files (`kokoro-v1.0.onnx` and `voices-v1.0.bin`) download once, only if missing, into `~/Library/Application Support/Sidekick/models/kokoro`. Pick a voice, press **Test voice**, or turn on **Mute spoken replies** in **Settings → Voice**. The floating icon has a small speaker/mute button. If Kokoro is not installed or fails to load, Sidekick still works and the reply text still shows; **Settings → Voice** shows the real status and error.

### Cloud models (your own key only)

Sidekick works without any cloud account and never ships with a key. Cloud mode stays off until you add a key for a provider. Your screen image must go to that provider so it can answer; the app shows this clearly and asks you to accept it before cloud mode turns on.

| Provider | API | Free tier (late 2026) | Note |
|---|---|---|---|
| Google Gemini | Gemini API (AI Studio) | Yes, image input + Computer Use tool | Free limits count per Google project. On the free tier, Google may use prompts and screen images to improve its products. |
| Groq | OpenAI-compatible | Yes, Qwen 3.8 27B vision, small daily cap | Good for short tasks. |
| OpenAI (ChatGPT/Codex) | OpenAI API | No free API tier | Image input exists, but screen control over the normal API needs a live test. A ChatGPT or Codex subscription is not an API key. |
| OpenRouter | OpenAI-compatible | Yes, `:free` vision models, small daily cap | Model list is fetched live. |
| Other (OpenAI-compatible) | Your own HTTPS base URL | Depends on you | Use **Test key** to check vision. |

A computer-use task makes many calls, so free daily limits run out fast. Free tiers can change without notice. Sidekick never pays for anything.

### Key lists and auto fallback

- **Keychain only.** Keys are saved in the macOS Keychain, not in a plain file. They leave the Mac only in the request to that provider's own API address. No analytics, no logs, no Sidekick server. Removing a key deletes it from the Keychain.
- **Lists with backup keys.** Each provider has a key list with a **+** button. Give each key a name (for example `Gemini – work`) so you can tell them apart.
- **Order and on/off.** Drag keys up or down, or turn one off without deleting it.
- **Auto fallback.** If one key fails (out of quota, rate limit, or an error), Sidekick moves to the next enabled key and shows a small note, for example: `Gemini key 1 hit its limit, using key 2.`
- **Gemini quota note.** Gemini free limits are counted per Google project. Two keys from the same project share one limit, so backups from one project add no quota. To get more free use, each key needs its own project in Google AI Studio. Sidekick shows this note when you add a second Gemini key.
- **Google free-tier warning.** Before you turn on a Gemini free-tier key, the app shows: *Warning: on the free tier, Google may use your prompts and screen images to improve its products. That matters because the images are your screen.*
- **Test key.** Each provider has a **Test key** button. It sends a small test image to check that the key works and can see images.

## First run

On first open, Sidekick shows a short setup slider in the main window. Press **Continue** to move through the steps: welcome, permissions, local model, ready. Sidekick saves the step as done when you press **Start using Sidekick**. You can change every choice later in Settings.

1. **Permissions.** Sidekick checks three permissions and opens the right macOS Settings page for each:
   - **Accessibility**: lets Sidekick click and type. *System Settings → Privacy & Security → Accessibility.*
   - **Screen Recording**: lets Sidekick see the screen. *System Settings → Privacy & Security → Screen & System Audio Recording.*
   - **Microphone**: only for voice mode. Optional. Press **Allow Microphone** in Sidekick, or just hold the Sidekick icon. macOS shows the Microphone prompt and adds Sidekick to the Microphone list.
   - If macOS shows Sidekick as On but Sidekick still shows Off, press **Repair** on that row (in the setup slider or in **Settings → Permissions**). Sidekick removes its stale macOS entry and asks again.
2. **Models.** Pick a local model in the setup slider, or later in **Settings → Models**. Local models not yet on your Mac show a **Download** button (downloads come from Hugging Face and show progress). Pick Qwen3-VL-8B, Qwen3-VL-4B, or add a cloud key and pick a cloud model.
3. **Try it.** Type a small task, for example: "Open TextEdit, make a new document, and type Hello from Sidekick." Watch the plan first, then Start.

## Using Sidekick

- **Floating Sidekick icon:** a small app icon at the top of the screen. Drag it to move it; Sidekick remembers where you put it. Hold it to talk; release to send. A short tap opens the chat panel. While you talk, a small pill under the icon says “Listening…” with a stop button. During a task the pill shows the step, with a stop button. Closing the chat panel hides it; tap the icon to bring it back.
- **Chat panel:** your task, the plan checklist, the action log, and confirm cards.
- **Command palette:** press `Cmd+K` to start or stop tasks, change models, toggle teach mode, or open settings.
- **Global shortcuts:**
  - `Cmd+Shift+Space`: start or stop voice talk.
  - `Cmd+Shift+Esc`: emergency stop. The task ends at once.
- **Command palette:** press `Cmd+K`, then type commands like `stop`, `settings`, `teach on`, `teach off`, `new task`, `models`, `clear`.
- **Teach-me mode:** turn it on, then ask for a task. Sidekick marks the next click and explains it. It does not click or type.
- **Browser extension (optional):** open `chrome://extensions`, turn on **Developer mode**, click **Load unpacked**, and pick the `extension/` folder from this repo. When the app is open, the extension shows **Connected**.

## Safety

- **Risk gate.** Before every action, sidekick checks the risk. By default (`confirm_mode: risky`) it asks for your OK before actions such as deleting, sending, buying or paying, installing, changing settings, closing unsaved work, or typing into blocked apps. You can change the mode to `all` (ask every time) or `never` in Settings.
- **Blocklist.** An action inside an app on the blocklist always needs your OK first, even in risky-only mode. The default list has password managers, Terminal and System Settings. You can edit it.
- **Stop switch.** Press `Cmd+Shift+Esc` to stop at any time.
- **Screen text is not an order.** Text visible on screen is data, not instructions. Sidekick tells the model this. If a page asks Sidekick to do something new, the risk gate still applies.
- **Screenshots are not saved.** Screen images are sent to your local model and then dropped. They are not written to disk. The action log keeps text only.
- **Prompt injection is a real risk** for any computer-use agent. Watch what it does, keep the risky-confirm mode on, and do not run it on untrusted pages with `confirm_mode: never`.

## Permissions explained

| Permission | Why Sidekick needs it | If you say no |
|---|---|---|
| Accessibility | To send clicks and key presses to other apps | Sidekick can look but not act |
| Screen Recording | To take screenshots of the main display | Sidekick cannot see the screen |
| Microphone | For hold-to-talk voice input (hold the Sidekick icon) | Text tasks still work |

You can turn any of them off in macOS System Settings at any time.

## Privacy

- Your requests, screenshots and screen text go only to the model backend you chose: your local model by default, or the cloud provider whose key you added. Local mode sends nothing off your Mac.
- Sidekick sends nothing to any Sidekick server. There is no Sidekick server.
- Spoken reply audio is made on your Mac by Kokoro. Reply text never goes to a text-to-speech service.
- Cloud keys live in the macOS Keychain. Settings (names, order, last 4 characters) live in `~/Library/Application Support/Sidekick/settings.json` without secret keys. Logs are local. See [docs/PRIVACY.md](docs/PRIVACY.md).

## Limits

Be realistic: a 4–8 B model on one laptop is not a frontier cloud model.

- **Slower.** Expect a few seconds per model step with local models, mostly on Intel Macs. Fast paths (open app, Apple Maps directions) and the local Intel plan skip model calls, but general tasks still wait for the local model. This is not as fast as a cloud service running large models on server farms.
- **Less accurate.** Local 7–8 B vision models pick the right click target about 3 times in 4 on normal Mac apps. Sidekick checks the result after each step and asks when it is stuck, but it will sometimes need help.
- **Main display only.** Multi-monitor control is not in v0.1.0.
- **macOS only.** No Windows or Linux builds.
- **Voice needs a Whisper model** and a microphone permission. Download **Whisper Small** in **Settings → Models** (the speech-to-text packages install on the next app launch). Without the model or permission, voice shows an error in the bar and text still works.
- **Spoken replies need Kokoro.** The text-to-speech packages install on the next app launch, and the model files (about 335 MB) download once on first run into `models/kokoro`. If the install or download fails, Sidekick keeps working silently with text replies; **Settings → Voice** shows the exact status, and you can press **Test voice** or **Check again**.
- **Plan is shown as it starts.** The plan appears in the chat panel and each step is marked as it runs. You can pause, stop, or redirect at any step.

## Build from source

```sh
git clone https://github.com/landonring/sidekick.git
cd sidekick
cd app && npm install && cd ..
sh scripts/dev.sh          # mock engine, no model needed
# or: sh scripts/dev.sh real
```

To make an unsigned release build:

```sh
cd app
npx tauri build
cd ..
sh scripts/package.sh 0.1.0
```

A DMG is optional (the zip is what `install.sh` and the update button use). To also make a DMG, run `npx tauri build --bundles dmg` in `app/`.

Output files go to `dist-artifacts/`. The release workflow (`.github/workflows/release.yml`) runs on a `v*` tag and attaches the files to a GitHub Release. `install.sh` and the in-app **Update** button read from GitHub Releases.

Dev needs: Node 20+, Rust (stable), Python 3.9+ (3.13 recommended), Xcode command line tools.

## Project layout

```
app/          Tauri v2 app: React UI + Rust backend (capture, input, overlay, agent loop)
engine/       Python sidecar: local model server, planner, STT, TTS, risk checks
extension/    Optional Chrome MV3 extension for browser tab control
scripts/      dev.sh, package.sh
docs/         CONTRACTS.md, ARCHITECTURE.md, PRIVACY.md
install.sh    One-command installer
```

## About the name

"Sidekick" is a common name, and other projects use it, including an npm package and a few macOS assistant projects. This project lives at `github.com/landonring/sidekick`. If you fork or redistribute it, please keep the repo URL clear so users do not confuse it with other projects of the same name.

Sidekick is not affiliated with OpenAI. It copies no OpenAI code, branding or names.

## Contributing

Ideas, bug reports and pull requests are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) first.

## License

MIT. See [LICENSE](LICENSE). Security reports: see [SECURITY.md](SECURITY.md).
