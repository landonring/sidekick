# Contributing to Sidekick

Thanks for helping. Sidekick is small and friendly to work on: a Tauri desktop app, a Python engine, and a Chrome extension.

## Before you code

1. Read [docs/CONTRACTS.md](docs/CONTRACTS.md). It defines the API and event shapes shared by the app, engine and extension. If you must change one, update that file in the same pull request and say why.
2. Read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the big picture.

## Develop

You need: Node 20+, Rust (stable), Python 3.10+ (3.13 recommended), Xcode command line tools, and macOS 13+.

```sh
# 1. App dependencies
cd app && npm install && cd ..

# 2. Start in dev mode with the mock engine (no model download)
sh scripts/dev.sh

# 3. Or with real local models
sh scripts/dev.sh real
```

Engine only:

```sh
cd engine
~/.local/bin/python3.13 -m venv .venv 2>/dev/null || python3 -m venv .venv
.venv/bin/pip install -r requirements.txt
.venv/bin/python -m uvicorn server:app --host 127.0.0.1 --port 47821
```

Set `SIDEKICK_MOCK=1` to run the engine without models. Tests should pass in mock mode, with no network and no model download:

```sh
cd engine && SIDEKICK_MOCK=1 SIDEKICK_ALLOW_MOCK=1 .venv/bin/python -m pytest -q
```

Extension: `chrome://extensions` → Developer mode → **Load unpacked** → `extension/`.

## Checks to run before a pull request

- `cd app && npm run build` (typecheck + UI build)
- `cd app/src-tauri && cargo check`
- Engine tests (above)
- `sh -n install.sh` if you touch the installer

Only mock-based tests run in CI. Do not add tests that need a GPU, a downloaded model, Accessibility permission, or Screen Recording permission.

## Style

- Keep it plain and small. No new dependencies unless they carry real weight, and never a paid service.
- Match the existing code: TypeScript strict, Rust `cargo fmt` + clippy (no warnings in new code), Python 3.10+ with type hints where easy.
- UI changes: follow the existing charcoal palette (`#121212`, `#181818`, `#242424`), 4px spacing, visible focus rings, and keyboard reachability.
- Safety changes need extra review. If you change the risk gate, the blocklist, the kill switch, or anything that sends clicks and keys, add a test and explain it in the pull request.

## Commit and pull request

- Small, focused pull requests. One change at a time.
- Say what changed and how you checked it. Screenshots or short recordings help for UI changes.
- Never commit secrets, API keys, model files, or `node_modules`.

## Where help is useful

- Test on Intel Macs and older macOS versions.
- Engine backends for llama.cpp (GGUF downloads), Ollama and MLX on Apple Silicon.
- Better prompts for click accuracy on plain Mac apps.
- Windows support (out of scope for v0.1.0, but a good long-term goal).

## License

By contributing you agree your work is licensed under the MIT License.
