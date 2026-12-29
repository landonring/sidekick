# Sidekick privacy

Sidekick is local-first. There is no Sidekick account and no Sidekick server. Nothing goes to the Sidekick project.

## What Sidekick captures

- **Screenshots** of your main display, while a task is running. Sidekick resizes them and sends them to the model backend you chose.
- **Text you type or say**, including the task goal and answers to questions.
- **Browser tab text** (first 8000 characters), only when you ask a browser task and the Chrome extension is connected.
- **Microphone audio**, only while you hold the Sidekick icon to talk with voice on (or after you press the voice shortcut).

Capturing starts when you start a task or hold to talk. It does not run in the background when Sidekick is idle. The microphone is opened only after macOS allows it; Sidekick asks macOS for microphone access itself and appears in System Settings → Privacy & Security → Microphone.

## Where data goes

| Your setup | Where screenshots and text go |
|---|---|
| Local model (llama.cpp, Ollama, MLX) | Stays on your Mac. Local mode sends nothing off your Mac. |
| Your own cloud key (optional) | To that provider's own HTTPS API address only, using your key. Nothing goes to the Sidekick project. |
| No model yet / mock mode | Nowhere. Mock mode uses fake data. |

Sidekick does not send telemetry, analytics, crash reports, or usage data anywhere.

### Cloud mode

The key stays on your Mac, but the screen image must go to the provider so it can answer. The app shows this clearly before you turn on a cloud model, and you must accept it first. Cloud mode stays off until you add a key.

Before you use a Google Gemini free-tier key on a screen task, the app shows this warning:

> Warning: on the free tier, Google may use your prompts and screen images to improve its products. That matters because the images are your screen.

When keys are in a list, Sidekick tries them in order. If one key fails (quota, rate limit, or error), it tries the next enabled key. A small note in the task log says so, for example: `Gemini key 1 hit its limit, using key 2.` Notes never contain key text.

Gemini free limits count per Google project. Two keys from the same Google project share one limit. Sidekick shows this note when you add a second Gemini key.

## What is saved on disk

| File | Contents |
|---|---|
| `settings.json` | Your settings, blocklist, and cloud key metadata: names, order, on/off, last 4 characters, and the chosen model. No secret keys. |
| macOS Keychain | Cloud API keys, service `app.sidekick.desktop.cloudkeys`. The engine receives keys in memory only and does not write them to disk. |
| Engine logs | Startup and error messages. No screenshots. No keys. |
| Downloaded models | Open model files in `~/Library/Application Support/Sidekick/models/` (including `models/kokoro` for spoken replies) |
| Engine environment | Python packages in `~/Library/Application Support/Sidekick/engine-venv/` |

**Not saved:** screenshots, screen video, microphone audio, and recorded clicks are kept in memory only and dropped when no longer needed. Temporary screenshot files from capture are deleted right after reading.

The action log in the app shows each action as text. It does not store pictures. If you clear the chat, the log is gone from the window. Log files may keep short error messages until you delete them.

## Voice

Hold-to-talk audio goes to the local Whisper model on your Mac. If you add a cloud key, voice still uses the local model only; Sidekick does not send audio to the cloud.

Spoken replies are made on your Mac by the local Kokoro model from reply text. No text is sent to a text-to-speech service. The WAV file is written to a temporary folder only for playback and is deleted right after it plays. You can mute spoken replies in **Settings → Voice** or with the speaker button on the floating icon.

## Browser extension

The extension talks only to `http://127.0.0.1:47820` on this Mac. It has no permission to reach any other site. It stores its connection status in Chrome's local extension storage.

## Your controls

- Quit Sidekick or press `Cmd+Shift+Esc` to stop at once.
- Turn off permissions in macOS System Settings at any time.
- Switch back to a local model in **Settings → Models** at any time. Local mode sends nothing off your Mac.
- Remove a key in **Settings → Cloud & keys**. Removing it deletes the key from the macOS Keychain. Turning cloud off in Settings → Models also stops all cloud calls at once.
- Delete `~/Library/Application Support/Sidekick/` to remove all local Sidekick data. Delete the app and the extension to remove the rest.

## Changes

If a future version adds any network call to a Sidekick-run service, this file will say so before that version ships. The project aims to keep "no Sidekick server" true.
