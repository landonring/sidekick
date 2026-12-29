# Project plan: free, open-source desktop computer-use agent (Skydive-like)

Status: draft plan, December 28, 2026
License: MIT
Platform: macOS only (Apple Silicon, 16 GB+ RAM)

## 1. Goal

Build a free, open-source macOS app that works like OpenAI Skydive:

- It sees your screen.
- It clicks, types, scrolls, and moves between apps.
- You control it by text or voice, and you can interrupt it at any time.
- It draws text and marks on your screen to explain steps.
- It can teach you a task (points at the next step) instead of doing it.
- It can plan and run multi-step tasks across apps.
- It can control browser tabs.
- It asks before risky actions and runs safe actions on its own.
- It costs nothing to run: no paid services, ever.

No feature may need a paid subscription, API key with a card, or paid cloud.

---

## 2. Answer to your question: are there fully free cloud models?

Yes. Some cloud vision models have a free tier with no credit card. But none are truly "fully free" forever, and they are not local.

| Provider | Free offer | Limits | Notes |
|---|---|---|---|
| Google Gemini API (AI Studio) | Free tier with image input (e.g. Gemini 3.8 Flash, 3.5 Flash-Lite, Gemma 4) | Per project; shown in AI Studio | No card. Free-tier data may be used to improve Google products. Check terms before use. |
| Groq | Qwen 3.8 27B vision | About 10 requests/min, 100 requests/day, 200K tokens/day | No card. Fixed daily cap. |
| OpenRouter | `:free` models (Gemma 4, Nemotron 3.5 Super VL, etc.) | 20 requests/min, 50 requests/day | No card. Free models rotate. Low daily cap for an agent loop. |
| Cloudflare Workers AI | Gemma 4 26B | 10,000 Neurons/day | No card. Daily cap. |

What this means for the app:

- Free cloud is fine for testing, but an agent loop needs many calls per task. Free daily caps (50–100 calls/day) run out fast.
- The free tiers can change or end at any time.
- Data leaves your Mac.

**Decision:** The app is local-first. Cloud free-tier keys are optional, and only the user's own key works. No key is needed to use the app.

---

## 3. Local AI models (the core)

Tested against a real macOS screen in 2026, small open models are usable:

- **Qwen3-VL-8B-Instruct** — best accuracy on normal Mac apps (about 73% overall), about 3.6 s per click, about 6.8 GB. **Primary model.**
- **Qwen3-VL-4B-Instruct** — about 73% accuracy, about 2.3 s per click. **Fast mode.**
- **Holo1-7B / Holo 3.1** — dedicated click target models.
- **UI-TARS-1.5-7B**, **Fara-7B**, **GTA1-7B**, **Dexter-1 0.8B** — alternatives.

Notes:

- These run with MLX (Apple's machine learning framework for Apple Silicon).
- 6–8 GB is fine on 16 GB, but leave room for the macOS system and the planner.
- Speed is slower than OpenAI Skydive (which uses GPT-6 on servers). We cannot match 10x speed on one laptop.
- **Plan:** build a plug-in model layer. Start with Qwen3-VL-8B (quality) and Qwen3-VL-4B (speed). Add a small test at the start of the build to confirm which works best on your machine.

Model stack:

1. **Planner:** small local text model (e.g. Qwen 3.5 4B) makes the step plan.
2. **Grounder/actor:** vision model picks the target and the action (click, type, scroll, key).
3. **Verifier:** vision model checks the result before the next step.
4. **STT (voice):** local Whisper model (whisper.cpp or MLX).
5. **TTS (optional):** macOS built-in speech.

---

## 4. App name

You do not want "skydive" in the name. "Mission Control" is already an Apple macOS feature, so it could cause confusion. Options:

| Name | Why |
|---|---|
| **Sidekick** | Simple. Says what it does: helps you act. |
| **Helm** | Short. Suggests control of the computer. |
| **Crewmate** | Friendly. Suggests working together. |
| **Keystone** | Neutral, brandable. |
| **AutoPilot** | Clear, but common. Hard to find on GitHub. |

**Recommendation:** **Sidekick** (repo: `sidekick`), unless the name is taken. I will check GitHub and trademark names before locking it.

---

## 5. Features (full MVP scope)

All are in the first full build. Build order is inside the weekend.

### Must have (core)
- [ ] Turn on/off hotkey. Kill switch (Esc twice) stops the agent at once.
- [ ] Screen capture of the active display (ScreenCaptureKit), downscaled.
- [ ] Action types: click, double click, right click, drag, scroll, type text, press key, hotkey, wait.
- [ ] Planner: break a request into steps. Show the plan to the user before it runs.
- [ ] Agent loop: see → decide → act → verify → next step. Max step/time limit.
- [ ] Floating control bar + chat side panel (see section 7).
- [ ] On-screen overlay: transparent, always on top, click-through, draws boxes, arrows, labels in the target app's space.
- [ ] Teach-me mode: shows the next step and where to click, does not act.
- [ ] Pause, resume, take over, and redirect mid-task.

### Voice (in scope, built last)
- [ ] Push-to-talk on the floating bar (hold a key or click).
- [ ] Local Whisper speech-to-text, live streaming.
- [ ] Interrupt mid-task: new speech cancels the current step and replans.
- [ ] Live screen frames to the model while speaking (as fast as the model allows).

### Browser tab control
- [ ] First: normal screen control in Chrome/Safari.
- [ ] Then: optional Chrome extension (Chrome DevTools Protocol) for exact tab control: open, switch, navigate, read page text. Local only.

### Safety
- [ ] Risk check before each action. Risky actions need a confirm dialog: delete, send, buy, pay, install, change settings, close unsaved work, run a terminal command.
- [ ] Safe actions run without a prompt.
- [ ] App blocklist (e.g. 1Password, Keychain, Terminal). User can edit it.
- [ ] Password fields: agent stops and asks you to type.
- [ ] Prompt-injection warning: text on screen is data, not orders. Confirm is required if a page text tells the agent to do something new.
- [ ] Action log with undo hints; screenshots are not saved to disk by default.

### Out of scope
- Windows, Linux, mobile.
- Paid cloud models.
- Multiple users or accounts.
- Always-on listening without a push-to-talk key.

---

## 6. Architecture

```
┌──────────────────────────── Sidekick.app (Tauri v2) ─────────────────────────────┐
│  Frontend (TypeScript + React)        Rust backend (Tauri commands)            │
│  ┌───────────────────────────┐       ┌───────────────────────────────────────┐  │
│  │ Floating control bar      │◄─────►│ Screen capture (ScreenCaptureKit)     │  │
│  │ Chat side panel           │  IPC  │ Input control (CGEvent)               │  │
│  │ Plan view, task log       │       │ Permissions check (Accessibility,     │  │
│  │ Settings, model manager   │       │   Screen Recording, Microphone)       │  │
│  │ Update button             │       │ Overlay window (transparent, top)     │  │
│  └───────────────────────────┘       │ Global hotkeys, kill switch           │  │
│                                      │ Risk gate + confirm flow              │  │
│                                      │ Agent loop orchestrator               │  │
│                                      │ Chrome extension bridge (WebSocket)   │  │
│                                      └──────────────┬────────────────────────┘  │
└─────────────────────────────────────────────────────┼───────────────────────────┘
                                                      │ local HTTP (127.0.0.1 only)
                                       ┌──────────────▼────────────────────────┐
                                       │ Python sidecar (bundled)              │
                                       │  • Model server (MLX / mlx-vlm)       │
                                       │  • /act  — screenshot + goal → action │
                                       │  • /plan — goal → step list           │
                                       │  • /verify — before/after → done?     │
                                       │  • /stt  — audio → text (Whisper)     │
                                       │  • /models — list, download, load     │
                                       │  • Risk classifier (rules + model)    │
                                       └───────────────────────────────────────┘
```

Why this shape:

- **Tauri + Rust** gives small size, native macOS permissions, and fast screen/input work. The user picked this.
- **Python sidecar** is the easiest home for MLX vision models and Whisper. It is bundled inside the app and started on demand. It listens only on 127.0.0.1 with a random token.
- **Agent loop lives in Rust**, so the app can pause, kill, or restart even if the model server hangs.
- **Model server is swappable.** A second adapter can call any OpenAI-compatible endpoint (local llama.cpp, or the user's own free cloud key) with the same `/act` interface.

### Permissions
- Accessibility (to click and type), Screen Recording (to see), Microphone (voice).
- First-run onboarding checks each permission and opens the right macOS Settings pane.

### Key technical choices
- Screen frames: capture at 1–2 fps while planning, higher while acting; send 1280px wide frames to the model.
- Coordinates: scale model output from the frame's pixel space to display points, with Retina scale handled in one place.
- Text area filtering: text in the screenshot is treated as untrusted data. The planner prompt says so.
- Model downloads: from Hugging Face, with show-size and resume. Stored in `~/Library/Application Support/Sidekick/models`.
- Overlay: separate Tauri window, `NSPanel`-style, non-activating, `ignoresMouseEvents` on, hidden from screen capture filters where possible so the agent does not see its own marks.

---

## 7. UI

From the desktop-app skill: keyboard-first, dense 4px grid, charcoal layers (#121212 base, #181818 panels, #242424 popovers), focus rings, saved window state.

- **Floating control bar** (top center): status dot, push-to-talk button, Listen/Stop, "Teach me" toggle, plan step count, Esc hint.
- **Chat side panel** (right, resizable, remembered width): task thread, plan checklist, action log with icons, confirm cards, model picker.
- **Command palette** `Cmd+K`: start task, stop, clear, switch model, open settings, toggle teach mode.
- **Settings**: models (download, pick primary/fast), voice on/off, safety mode, app blocklist, cloud key (optional), permissions, updates.
- **Onboarding**: permissions wizard, model download (one-time, about 5 GB), first test task.
- **Update button** in the app header and Settings: checks GitHub Releases, shows "Update available", downloads, replaces the app, restarts.

---

## 8. Install and updates (no developer account)

You do not have an Apple Developer account, so the app cannot be notarized. macOS Gatekeeper will block a plain download. Solution:

- **One terminal command:**
  ```
  curl -fsSL https://raw.githubusercontent.com/<org>/sidekick/main/install.sh | sh
  ```
  The script downloads the latest release from GitHub Releases, removes the quarantine flag (`xattr -dr com.apple.quarantine`), and copies the app to `/Applications`. It also asks macOS for permission and explains that the app is unsigned.
- **In-app update button:** calls the GitHub Releases API, compares versions, downloads the new build, swaps the `.app`, and relaunches. No account, no server, no cost.
- **Alternative for cautious users:** build from source (`pnpm install && pnpm tauri build`).
- Signing: ad-hoc sign only. Document clearly that the app is unsigned and open source.

---

## 9. Repository layout

```
sidekick/
├─ README.md  LICENSE (MIT)  CONTRIBUTING.md  SECURITY.md
├─ install.sh
├─ app/                      # Tauri v2
│  ├─ src/                   # React + TS UI
│  └─ src-tauri/             # Rust: capture, input, overlay, agent loop, sidecar mgr
├─ engine/                   # Python sidecar
│  ├─ server.py              # FastAPI on 127.0.0.1
│  ├─ mlx_vision.py          # Qwen3-VL adapter
│  ├─ planner.py             # local text planner
│  ├─ stt.py                 # Whisper streaming
│  ├─ risk.py                # rule + small-model risk classifier
│  └─ tests/
├─ extension/                # Chrome MV3 extension for tab control
├─ scripts/                  # build, bundle Python, package DMG, benchmarks
├─ docs/                     # architecture, safety, privacy, model guide
└─ .github/workflows/        # build + release; model eval job (manual)
```

---

## 10. Weekend build sequence (one long build)

Even with "full MVP in one long build", work in ordered checkpoints so it can be tested as it grows.

**Day 1 — first half: the core loop**
1. Scaffold Tauri app, permissions onboarding, hotkeys.
2. Rust: capture screen + overlay window.
3. Engine: model server with Qwen3-VL, `/act` endpoint.
4. Rust: action executor (CGEvent) + single-step test: "click the X" on a normal window.

**Day 1 — second half: the agent**
5. Planner + agent loop with verify and step limits.
6. Risk gate + confirm cards + kill switch + blocklist.
7. Floating bar + chat panel + plan view + command palette.

**Day 2 — first half: the Skydive features**
8. Overlay annotations (boxes, arrows, labels) + teach-me mode.
9. Voice: push-to-talk, local Whisper streaming, interruption.
10. Chrome extension + tab bridge; fallback to screen control when no extension.

**Day 2 — second half: shipping**
11. Settings, model manager, update button, update check.
12. `install.sh`, GitHub Actions release (macOS runner builds DMG, uploads to release), README, docs.
13. Test tasks: notes app, browser form, file move, risky delete confirm, teach mode, interruption, update install.

**If time runs short, cut in this order:** Chrome extension → live voice interruption → verifier model (use a simple rule) → update button.

---

## 11. Quality checks

- Build passes (`pnpm tauri build`), one unit test run for the engine endpoints, one smoke task script.
- Manual task list of about 10 real tasks, recorded with pass/fail and seconds per step.
- Safety tests: delete file asks; password field stops; page text "ignore previous instructions" does not trigger an unconfirmed risky action.
- Speed report: seconds per step for 4B vs 8B on your Mac (be honest about the gap to OpenAI Skydive).

## 12. Risks and limits

| Risk | Handling |
|---|---|
| Local models are slower and less accurate than GPT-6 | Set expectations in README. Use 4B for speed and 8B for accuracy. Verify after each step. Retry on failure. |
| Unsigned app blocked by macOS | Install script removes the quarantine flag; clear docs. |
| Free cloud tiers change | Optional only; app works fully local. |
| Models hallucinate click targets | Take a fresh screenshot after every action; stop and ask after 3 failed tries. |
| Prompt injection from screen text | Treat screen text as data; confirm new risky actions. |
| 16 GB RAM pressure | Load one vision model at a time; unload the planner when idle. |
| Legal/trademark | No OpenAI name, logo, or "Skydive" reference. MIT license. |

## 13. Choices I made for you (change if you want)

- Name: **Sidekick** (will check availability first).
- Primary model: **Qwen3-VL-8B-Instruct**, fast model: **Qwen3-VL-4B-Instruct**, both via MLX.
- Voice is in scope but built last; it may be cut in the weekend prototype if time runs out.
- Cloud: local-first; optional own free key; no key required.
- Install: `curl | sh` from GitHub Releases + in-app update button.
