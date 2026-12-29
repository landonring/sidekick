# Sidekick engine

Local Python service for Sidekick. It runs the AI model, builds prompts, checks risk, and does speech-to-text and text-to-speech. The Rust app talks to it only on `127.0.0.1`.

Full API contract: `../docs/CONTRACTS.md`.

## Run

The app starts the engine for you. To run it by hand:

```bash
python3 engine/bootstrap.py           # creates ~/Library/Application Support/Sidekick/engine-venv
SIDEKICK_TOKEN=dev SIDEKICK_PORT=47821 \
  ~/Library/Application\ Support/Sidekick/engine-venv/bin/python engine/server.py
```

Mock mode (no models, deterministic replies):

```bash
SIDEKICK_MOCK=1 SIDEKICK_TOKEN=dev engine/.venv/bin/python engine/server.py
curl -H "X-Sidekick-Token: dev" http://127.0.0.1:47821/health
```

## Environment

| Variable | Use |
|---|---|
| `SIDEKICK_PORT` | Port (default `47821`) |
| `SIDEKICK_TOKEN` | Required header `X-Sidekick-Token` (all routes except `/` and `/health`) |
| `SIDEKICK_MOCK=1` | Use the mock backend |
| `SIDEKICK_ALLOW_MOCK=1` | Allow mock as a last-resort fallback |
| `SIDEKICK_BACKEND` | Force `llamacpp`, `ollama`, `mlx`, `cloud` or `mock` |
| `SIDEKICK_MODELS_DIR` | Model folder (default `~/Library/Application Support/Sidekick/models`) |
| `SIDEKICK_APP_SUPPORT` | App data folder |
| `SIDEKICK_SETTINGS_FILE` | Engine settings JSON |
| `SIDEKICK_CLOUD_BASE_URL` / `_API_KEY` / `_MODEL` | Optional free cloud (OpenAI-compatible) |
| `SIDEKICK_LLAMA_SERVER` | Path to `llama-server` binary |
| `SIDEKICK_OLLAMA_URL` | Ollama URL (default `http://127.0.0.1:11434`) |
| `SIDEKICK_LLM_PLAN=1` | Force the model planner on Intel CPU backends (default uses the instant local plan there) |
| `SIDEKICK_WHISPER_URL` / `_API_KEY` / `_MODEL` | Remote transcription fallback |

## Backends (auto-detected in this order)

1. **llamacpp** — needs a `llama-server` binary and a GGUF model under the models folder. The engine starts `llama-server` itself on a free local port, with `--mmproj` when a vision projector file is present.
2. **ollama** — uses a running Ollama at `127.0.0.1:11434`. Needs a vision model (for example `ollama pull moondream`).
3. **mlx** — Apple Silicon only, needs `mlx-vlm` from `requirements-optional.txt`. Experimental.
4. **cloud** — optional. The user's own key for a free OpenAI-compatible tier (Google Gemini API, Groq, OpenRouter, ...). No key is needed for the app to work.
5. **mock** — only with `SIDEKICK_MOCK=1`, or last with `SIDEKICK_ALLOW_MOCK=1`.

`/health` reports the chosen backend and a clear error when nothing is ready.

## Speed choices

- On Intel Macs with a local CPU backend (`ollama` or `llamacpp`), `POST /plan` returns an instant rule-based plan (`prompts.quick_plan`) instead of waiting about 10 seconds for the 4B model. The step loop still gets the full goal on every turn. Set `SIDEKICK_LLM_PLAN=1` to force the model planner. Apple Silicon, cloud and mock plans work as before.
- Text-action prompts keep buttons, fields, tabs, links and rows first, and trim long static text to a small budget (about 4200 characters). History is capped at six lines. This lowers CPU prefill time.
- Prompts tell the model to focus a text field before typing, and never to finish with an answer that says the information is missing. If the answer is not visible, it must click the control that shows it (for example Directions).
- Apple Maps driving-direction goals and simple open-app goals are handled in the Rust app before `/plan` or `/act` is called, so those requests do not wait for the engine model at all.

## Local models

The catalog (`models.py`) uses real Hugging Face repos:

- Qwen3-VL 8B and 4B GGUF (Qwen) — vision and fast
- Qwen3.5 4B GGUF (unsloth) — planner
- Whisper small (Systran/faster-whisper-small) — speech-to-text

`/models/pull` downloads into the models folder and shows progress. Pull is one file at a time.

Text-to-speech has its own files under `models/kokoro` (`kokoro-v1.0.onnx` and `voices-v1.0.bin`). They are not in the `/models` catalog: `tts.py` downloads them automatically once on first run, only when missing, from the kokoro-onnx model-files-v1.1 release:

- https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.1/kokoro-v1.0.onnx
- https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.1/voices-v1.0.bin

## Voice

### Speech-to-text

`bootstrap.py` installs the optional speech-to-text packages from `requirements-stt.txt` (`faster-whisper`, with `av` pinned to 16.x) into the engine venv on the next launch. If that pip step fails, the base app still runs and voice stays off with a clear message in the bar.

The engine loads the Whisper model from the Sidekick models folder (`models/whisper-small`, downloaded from **Settings → Models**). It does not need a Hugging Face download at voice time. `POST /stt` returns 503 with a readable message when the model is missing or no backend is installed, and the bar shows the error instead of doing nothing.

On Apple Silicon, `mlx-whisper` is still detected as a fallback when `faster-whisper` is absent. On Intel Macs, use `faster-whisper`; MLX is not available.

### Text-to-speech (Kokoro)

`bootstrap.py` installs the optional `requirements-tts.txt` packages (`kokoro-onnx`, Apache 2.0 model, CPU ONNX Runtime) on the next launch, next to the speech-to-text install. If the pip step fails, the base app still runs and spoken replies stay off with a readable error in **Settings → Voice**.

The engine keeps the model files in the Sidekick models folder under `models/kokoro`. On first run, if either file is missing, a background thread downloads `kokoro-v1.0.onnx` and `voices-v1.0.bin` once. Later runs reuse the files and do not download again. `GET /tts/status` reports `ready`, `loading`, `progress`, `mode`, the available voice ids, and a readable `error` (missing install, downloading, loading, or load failure).

Only five built-in Kokoro voices are exposed. No voice cloning is used:

| Voice | Id | Tone | Default rate |
|---|---|---|---|
| Bella | `af_bella` | American female, warm | 1.0 |
| Michael | `am_michael` | American male, calm | 1.0 |
| Emma | `bf_emma` | British female | 1.0 |
| Onyx | `am_onyx` | American male, deep | 1.0 |
| George (Jarvis-style) | `bm_george` | British male, formal, slow | 0.9 |

- `GET /tts/voices` returns the five voices with `id`, `label`, `description`, `language`, and `rate`.
- `POST /tts` takes JSON `{"text": "...", "voice": "af_bella", "speed": 1.0}` and returns `audio/wav` (24 kHz mono 16-bit). `text` is required and limited to 4000 characters; `voice` defaults to `af_bella`; `speed` is an optional multiplier from 0.5 to 2.0 applied to the voice's rate. Unknown voices return 400, long text returns 413, and a missing install, loading model, or failed load returns 503 with a readable `detail`.
- Long replies are split into short chunks (about 240 characters, at sentence, clause, then word boundaries) and synthesized in order with a short pause between chunks, then joined into one WAV. Each chunk's audio is cached in a small LRU cache keyed by voice, rate, and text, so repeated short lines (for example "Opening Spotify.") are not synthesized again.
- The Rust app speaks the same short lines the floating icon shows (action `say` lines, questions, and the final reply), plays the WAV with `/usr/bin/afplay`, and stops the old line when a newer one starts, when the task stops, or when the user mutes.
- If Kokoro is absent or fails, `/tts` fails softly with 503; nothing else in the engine stops working.

## Tests

```bash
python3 -m venv engine/.venv
engine/.venv/bin/pip install -r engine/requirements.txt pytest
cd engine && .venv/bin/python -m pytest -q
```

Mock mode is used by the test suite; real voice is tested by hand with a short recording after downloading Whisper Small. The TTS tests use a fake Kokoro engine and dummy files, so they do not need the real model or network.
