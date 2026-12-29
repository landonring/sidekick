"""Sidekick engine HTTP API (FastAPI). See docs/CONTRACTS.md.

Run:  python engine/server.py
Env:
  SIDEKICK_PORT             listen port (default 47821)
  SIDEKICK_TOKEN            required X-Sidekick-Token for all routes except / and /health
  SIDEKICK_MOCK=1           deterministic mock backend (tests / no models)
  SIDEKICK_ALLOW_MOCK=1     allow mock as last-resort fallback
  SIDEKICK_MODELS_DIR       model folder override
  SIDEKICK_APP_SUPPORT      app data folder override
  SIDEKICK_BACKEND          force one backend: llamacpp | ollama | mlx | cloud | mock
"""
from __future__ import annotations

import json
import logging
import os
import platform
import subprocess
import sys
import threading
from pathlib import Path
from typing import Any, Dict, Optional

ENGINE_DIR = Path(__file__).resolve().parent
if str(ENGINE_DIR) not in sys.path:
    sys.path.insert(0, str(ENGINE_DIR))

from fastapi import Body, FastAPI, File, Form, Request, UploadFile  # noqa: E402
from fastapi.middleware.cors import CORSMiddleware  # noqa: E402
from fastapi.responses import JSONResponse, Response  # noqa: E402

import backends  # noqa: E402
import cloud  # noqa: E402
import models  # noqa: E402
import prompts  # noqa: E402
import risk  # noqa: E402
import stt as stt_module  # noqa: E402
import tts as tts_module  # noqa: E402

VERSION = "0.1.0"
log = logging.getLogger("sidekick.engine")
logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(name)s: %(message)s")


# ---------------------------------------------------------------------------
# Settings + runtime
# ---------------------------------------------------------------------------

def settings_path() -> Path:
    env = os.environ.get("SIDEKICK_SETTINGS_FILE")
    if env:
        return Path(env).expanduser()
    return models.app_support_dir() / "engine-settings.json"


def load_settings() -> Dict[str, Any]:
    try:
        p = settings_path()
        if p.is_file():
            data = json.loads(p.read_text(encoding="utf-8"))
            if isinstance(data, dict):
                return data
    except Exception:  # noqa: BLE001
        log.exception("Could not read engine settings")
    return {}


def save_settings(data: Dict[str, Any]) -> None:
    p = settings_path()
    try:
        p.parent.mkdir(parents=True, exist_ok=True)
        tmp = p.with_suffix(".tmp")
        tmp.write_text(json.dumps(data, indent=2), encoding="utf-8")
        os.replace(tmp, p)
    except Exception:  # noqa: BLE001
        log.exception("Could not save engine settings")


def hardware_info() -> Dict[str, Any]:
    machine = platform.machine() or "unknown"
    apple = platform.system() == "Darwin" and machine == "arm64"
    chip = os.environ.get("SIDEKICK_CHIP", "").strip()
    if not chip and platform.system() == "Darwin":
        try:
            r = subprocess.run(
                ["sysctl", "-n", "machdep.cpu.brand_string"],
                capture_output=True, text=True, timeout=2,
            )
            chip = (r.stdout or "").strip()
        except Exception:  # noqa: BLE001
            chip = ""
    if not chip:
        chip = platform.processor() or machine
    ram_gb = 0.0
    try:
        ram_gb = round(
            os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES") / float(1024 ** 3), 1
        )
    except Exception:  # noqa: BLE001
        pass
    return {"arch": machine, "apple_silicon": apple, "ram_gb": ram_gb, "chip": chip}


class Runtime:
    def __init__(self) -> None:
        self.lock = threading.RLock()
        self.pull = models.PullManager()
        self.engine = backends.Engine()
        self.stt = stt_module.Stt()
        self.tts = tts_module.Tts()
        self.settings = load_settings()
        self._apply_settings()

    def _apply_settings(self) -> None:
        active = models.default_active()
        stored_active = self.settings.get("active")
        if isinstance(stored_active, dict):
            for key in models.KINDS:
                mid = stored_active.get(key)
                if isinstance(mid, str) and models.get_entry(mid) and models.get_entry(mid)["kind"] == key:
                    active[key] = mid
        cloud = self.settings.get("cloud") if isinstance(self.settings.get("cloud"), dict) else {}
        self.engine.configure(active, cloud)
        self.engine.detect()
        self.stt.detect()
        self.tts.detect()

    def active(self) -> Dict[str, str]:
        return self.engine.active()

    def models_payload(self) -> Dict[str, Any]:
        return {
            "backend": self.engine.info(),
            "active": self.active(),
            "catalog": models.catalog(),
            "pull": self.pull.status(),
        }


_rt_lock = threading.Lock()
_rt: Optional[Runtime] = None


def get_runtime() -> Runtime:
    global _rt
    if _rt is None:
        with _rt_lock:
            if _rt is None:
                _rt = Runtime()
    return _rt


def reset_runtime() -> None:
    """Test helper: rebuild runtime from env/settings."""
    global _rt
    with _rt_lock:
        _rt = None


# ---------------------------------------------------------------------------
# App
# ---------------------------------------------------------------------------

app = FastAPI(title="sidekick-engine", version=VERSION)
app.add_middleware(
    CORSMiddleware,
    allow_origins=["*"],
    allow_methods=["*"],
    allow_headers=["*"],
)

PUBLIC_PATHS = ("/", "/health")


@app.middleware("http")
async def token_middleware(request: Request, call_next):
    token = os.environ.get("SIDEKICK_TOKEN", "")
    if token and request.url.path not in PUBLIC_PATHS:
        if request.headers.get("X-Sidekick-Token", "") != token:
            return JSONResponse({"detail": "unauthorized"}, status_code=401)
    return await call_next(request)


def _err(message: str, status: int = 400) -> JSONResponse:
    return JSONResponse({"detail": message}, status_code=status)


@app.get("/")
def root() -> Dict[str, str]:
    return {"name": "sidekick-engine", "version": VERSION}


@app.get("/health")
def health() -> Dict[str, Any]:
    rt = get_runtime()
    return {
        "ok": True,
        "version": VERSION,
        "hardware": hardware_info(),
        "backend": rt.engine.info(),
    }


@app.get("/models")
def get_models() -> Dict[str, Any]:
    return get_runtime().models_payload()


@app.post("/models/pull")
def pull_model(payload: Dict[str, Any] = Body(...)) -> Any:
    rt = get_runtime()
    model_id = str((payload or {}).get("id") or "")
    entry = models.get_entry(model_id)
    if entry is None:
        return _err("Unknown model id: {}".format(model_id))
    if models.is_installed(entry, check_ollama=True):
        return rt.models_payload()
    try:
        rt.pull.start(entry, models.models_dir())
    except models.PullError as exc:
        return _err(str(exc), status=409)
    return rt.models_payload()


@app.post("/models/active")
def set_active(payload: Dict[str, Any] = Body(...)) -> Any:
    rt = get_runtime()
    patch = payload if isinstance(payload, dict) else {}
    active = rt.active()
    for key, value in patch.items():
        if key not in models.KINDS:
            return _err("Unknown setting: {}".format(key))
        entry = models.get_entry(str(value))
        # The fast 4B vision model can fill the "vision" role too (the app's
        # active_local setting may be qwen3-vl-4b).
        wrong_kind = entry is not None and entry["kind"] != key and not (
            key == "vision" and entry["kind"] == "fast"
        )
        if entry is None or wrong_kind:
            return _err("Model '{}' is not valid for '{}'".format(value, key))
        active[key] = str(value)
    with rt.lock:
        rt.settings["active"] = active
        save_settings(rt.settings)
        rt.engine.set_active(active)
    return rt.models_payload()


@app.post("/models/unload")
def unload_models() -> Dict[str, Any]:
    get_runtime().engine.unload()
    return {"ok": True}


# ---------------------------------------------------------------------------
# Cloud providers, key fallback config, live key tests
# ---------------------------------------------------------------------------

@app.get("/cloud/providers")
def cloud_providers() -> Dict[str, Any]:
    return cloud.providers_payload()


@app.post("/cloud/config")
def cloud_config(payload: Dict[str, Any] = Body(...)) -> Dict[str, Any]:
    rt = get_runtime()
    body = payload if isinstance(payload, dict) else {}
    rt.engine.set_cloud(body)
    return {"ok": True, "backend": rt.engine.info()}


@app.post("/cloud/test")
def cloud_test(payload: Dict[str, Any] = Body(...)) -> Dict[str, Any]:
    body = payload if isinstance(payload, dict) else {}
    return cloud.test_key(body)


@app.post("/cloud/models")
def cloud_models(payload: Dict[str, Any] = Body(...)) -> Dict[str, Any]:
    body = payload if isinstance(payload, dict) else {}
    return cloud.list_models(body)


def _with_note(rt: Runtime, result: Dict[str, Any]) -> Dict[str, Any]:
    """Attach a key-fallback note (if any) to a response."""
    try:
        note = rt.engine.take_note()
    except Exception:  # noqa: BLE001
        note = None
    if note:
        out = dict(result) if isinstance(result, dict) else {"result": result}
        out["note"] = str(note)
        return out
    return result


def fast_plan_enabled(engine_name: str) -> bool:
    """Use the instant local plan on slow Intel CPU backends.

    Planning with a 4B model takes about 10 seconds on an Intel CPU, while the
    step loop already sees the full goal on every turn. Apple Silicon and cloud
    models plan fast, so they keep the model planner. Set SIDEKICK_LLM_PLAN=1
    to force the model planner.
    """
    if os.environ.get("SIDEKICK_LLM_PLAN") == "1":
        return False
    if engine_name not in ("ollama", "llamacpp"):
        return False
    return not bool(hardware_info().get("apple_silicon"))


@app.post("/plan")
def plan(payload: Dict[str, Any] = Body(...)) -> Dict[str, Any]:
    rt = get_runtime()
    goal = str((payload or {}).get("goal") or "").strip()
    history = (payload or {}).get("history")
    if rt.engine.is_mock:
        return prompts.validate_plan(backends.mock_plan(goal), goal)
    if not rt.engine.ready:
        return _with_note(rt, prompts.fallback_plan(goal))
    engine_name = str(rt.engine.info().get("name") or "")
    if fast_plan_enabled(engine_name):
        return _with_note(rt, prompts.quick_plan(goal))
    try:
        raw = rt.engine.chat("planner", prompts.build_plan_messages(goal, history), max_tokens=500)
        return _with_note(rt, prompts.validate_plan(raw, goal))
    except Exception as exc:  # noqa: BLE001
        log.warning("plan failed, using fallback: %s", exc)
        return _with_note(rt, prompts.fallback_plan(goal))


@app.post("/act")
def act(payload: Dict[str, Any] = Body(...)) -> Dict[str, Any]:
    rt = get_runtime()
    body = payload if isinstance(payload, dict) else {}
    mode = str(body.get("mode") or "act")
    if rt.engine.is_mock:
        return prompts.validate_action(backends.mock_act(body), mode)
    if not rt.engine.ready:
        return _with_note(
            rt,
            prompts.ask_action(
                "No model is ready. Open Settings to download a local model or add a cloud key.",
                "No model is ready.",
            ),
        )
    try:
        ui_text = str(body.get("ui_text") or "").strip()
        if ui_text:
            # Local text mode: the screen arrives as an Accessibility list, so no
            # image is encoded and prefill is much faster on CPU.
            raw = rt.engine.chat("fast", prompts.build_text_act_messages(body), max_tokens=220, temperature=0.0)
        else:
            raw = rt.engine.chat("vision", prompts.build_act_messages(body), max_tokens=500, temperature=0.0)
    except Exception as exc:  # noqa: BLE001
        log.warning("act failed: %s", exc)
        return _with_note(
            rt,
            prompts.ask_action(
                "The model failed: {}. What should I do next?".format(str(exc)[:140]),
                "The model failed.",
            ),
        )
    return _with_note(rt, prompts.validate_action(raw, mode))


@app.post("/answer")
def answer(payload: Dict[str, Any] = Body(...)) -> Dict[str, Any]:
    rt = get_runtime()
    body = payload if isinstance(payload, dict) else {}
    ui_text = str(body.get("ui_text") or "").strip()
    if rt.engine.is_mock or not rt.engine.ready or not ui_text:
        return _with_note(rt, {"answer": ""})
    try:
        raw = rt.engine.chat("fast", prompts.build_answer_messages(body), max_tokens=160, temperature=0.0)
        return _with_note(rt, prompts.validate_answer(raw))
    except Exception as exc:  # noqa: BLE001
        log.warning("answer failed: %s", exc)
        return _with_note(rt, {"answer": ""})


@app.post("/verify")
def verify(payload: Dict[str, Any] = Body(...)) -> Dict[str, Any]:
    rt = get_runtime()
    body = payload if isinstance(payload, dict) else {}
    if rt.engine.is_mock:
        return backends.mock_verify()
    if not rt.engine.ready:
        return {"done": True, "reason": "assumed"}
    engine_name = str(rt.engine.info().get("name") or "")
    if engine_name in ("ollama", "llamacpp", "mlx"):
        # Local models are slow at vision; a pixel diff answers "did the screen
        # change?" in milliseconds instead of two extra image prefill passes.
        return _with_note(rt, backends.local_verify(body))
    try:
        raw = rt.engine.chat("vision", prompts.build_verify_messages(body), max_tokens=250, temperature=0.0)
        return _with_note(rt, prompts.validate_verify(raw))
    except Exception as exc:  # noqa: BLE001
        log.warning("verify failed: %s", exc)
        return _with_note(rt, {"done": True, "reason": "assumed"})


@app.post("/risk")
def risk_check(payload: Dict[str, Any] = Body(...)) -> Dict[str, Any]:
    body = payload if isinstance(payload, dict) else {}
    return risk.check_risk(body.get("action"), str(body.get("goal") or ""))


@app.get("/stt/status")
def stt_status() -> Dict[str, Any]:
    return get_runtime().stt.status()


@app.post("/stt")
async def stt_endpoint(audio: UploadFile = File(...), final: str = Form("1")) -> Any:
    rt = get_runtime()
    data = await audio.read()
    final_bool = str(final).strip().lower() not in ("0", "false", "no", "")
    try:
        text = rt.stt.transcribe(data, audio.content_type or "audio/webm", final_bool)
        return {"text": text, "final": final_bool}
    except stt_module.SttError as exc:
        return _err(str(exc), status=503)
    except Exception as exc:  # noqa: BLE001
        # Keep temp file paths and other internals out of the reply.
        log.warning("stt failed: %s", exc)
        return _err("Speech-to-text failed. Press the icon and try again.", status=503)


@app.get("/tts/status")
def tts_status() -> Dict[str, Any]:
    return get_runtime().tts.status()


@app.get("/tts/voices")
def tts_voices() -> Dict[str, Any]:
    return get_runtime().tts.voices_payload()


@app.post("/tts")
def tts_endpoint(payload: Dict[str, Any] = Body(...)) -> Any:
    rt = get_runtime()
    body = payload if isinstance(payload, dict) else {}
    text = body.get("text")
    voice = body.get("voice")
    speed = body.get("speed")
    try:
        result = rt.tts.synthesize(text, voice, speed)
    except tts_module.TtsError as exc:
        return _err(str(exc), status=exc.status)
    except Exception as exc:  # noqa: BLE001
        log.warning("tts failed: %s", exc)
        return _err("Text-to-speech failed. Check Settings > Voice and try again.", status=503)
    return Response(
        content=result.wav,
        media_type="audio/wav",
        headers={
            "Cache-Control": "no-store",
            "X-Sidekick-Voice": result.voice,
            "X-Sidekick-Speed": "{:.3f}".format(result.speed),
            "X-Sidekick-Chunks": str(result.chunks),
            "X-Sidekick-Cache": result.cache,
            "X-Sidekick-Max-Text": str(tts_module.MAX_TEXT_CHARS),
        },
    )


@app.exception_handler(Exception)
async def unhandled_exception(_request: Request, exc: Exception):
    log.exception("Unhandled error: %s", exc)
    return JSONResponse({"detail": "internal error: {}".format(str(exc)[:200])}, status_code=500)


def main() -> None:
    import uvicorn

    host = os.environ.get("SIDEKICK_HOST", "127.0.0.1")
    port = int(os.environ.get("SIDEKICK_PORT", "47821"))
    get_runtime()  # detect backend before serving
    uvicorn.run(app, host=host, port=port, log_level="info")


if __name__ == "__main__":
    main()
