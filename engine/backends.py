"""Model backends: llama.cpp, Ollama, MLX (Apple Silicon), free cloud, mock.

Detection order: llama.cpp -> Ollama -> MLX -> cloud -> (mock only when allowed).
Set ``SIDEKICK_BACKEND`` to force one. Set ``SIDEKICK_MOCK=1`` for mock mode.
"""
from __future__ import annotations

import base64
import importlib.util
import io
import json
import os
import platform
import re
import shutil
import socket
import subprocess
import threading
import time
from pathlib import Path
from typing import Any, Dict, List, Optional

import httpx

import cloud as cloud_mod
import models

VERSION = "0.1.0"

VISION_WORDS = (
    "moondream",
    "llava",
    "vision",
    "vl",
    "gemma3",
    "gemma4",
    "minicpm",
    "pixtral",
    "granite3.2-vision",
    "granitemoondream",
)


def _free_port() -> int:
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])
    finally:
        s.close()


def _mime_of(data_uri_or_b64: str, default: str = "image/jpeg") -> str:
    if data_uri_or_b64.startswith("data:") and ";base64," in data_uri_or_b64:
        return data_uri_or_b64[5:].split(";", 1)[0] or default
    return default


def _strip_data_uri(value: str) -> str:
    if value.startswith("data:") and ";base64," in value:
        return value.split(";base64,", 1)[1]
    return value


def local_verify(payload: Dict[str, Any]) -> Dict[str, Any]:
    """Fast local step check: compare two small grayscale screenshots.

    Avoids a second full vision call after every action on CPU, which used to
    double or triple the time per step. Returns the same contract as the
    vision verifier: {"done": bool, "reason": str}.
    """
    before = _strip_data_uri(str(payload.get("before_b64") or ""))
    after = _strip_data_uri(str(payload.get("after_b64") or ""))
    if not before or not after:
        return {"done": True, "reason": "assumed"}
    try:
        from PIL import Image, ImageChops, ImageStat
    except Exception:  # noqa: BLE001
        return {"done": True, "reason": "assumed"}
    try:
        a = Image.open(io.BytesIO(base64.b64decode(before))).convert("L").resize((64, 36))
        b = Image.open(io.BytesIO(base64.b64decode(after))).convert("L").resize((64, 36))
        diff = ImageChops.difference(a, b)
        stat = ImageStat.Stat(diff)
        mean = float(stat.mean[0]) if stat.mean else 0.0
        hist = diff.histogram()
        total = float(64 * 36)
        changed = sum(hist[12:]) / total
        changed_any = sum(hist[4:]) / total
        if mean >= 0.6 or changed >= 0.008 or changed_any >= 0.04:
            return {"done": True, "reason": "Screen changed"}
        return {"done": False, "reason": "No visible change yet"}
    except Exception:  # noqa: BLE001
        return {"done": True, "reason": "assumed"}


def _chat_completions_url(base_url: str) -> str:
    base = (base_url or "").strip().rstrip("/")
    if base.endswith("/chat/completions"):
        return base
    return base + "/chat/completions"


# ---------------------------------------------------------------------------
# Base
# ---------------------------------------------------------------------------

class BaseBackend:
    name = "none"
    ready = False
    supports_vision = False
    error: Optional[str] = None

    def chat(self, kind: str, messages: List[Dict[str, Any]], max_tokens: int = 512,
             temperature: float = 0.1) -> str:
        raise NotImplementedError

    def unload(self) -> None:
        pass

    def info(self) -> Dict[str, Any]:
        return {"name": self.name, "ready": bool(self.ready), "error": self.error}


class MockBackend(BaseBackend):
    name = "mock"
    ready = True
    supports_vision = True
    error = None

    def chat(self, kind: str, messages: List[Dict[str, Any]], max_tokens: int = 512,
             temperature: float = 0.1) -> str:
        return '{"action":"done","say":"Mock backend: task complete."}'


class OpenAICompatBackend(BaseBackend):
    """Shared chat-completions client for Ollama, cloud and llama.cpp."""

    def __init__(self, name: str, base_url: str, api_key: Optional[str] = None,
                 model_for=None) -> None:
        self.name = name
        self.base_url = base_url.rstrip("/")
        self.api_key = api_key
        self._model_for = model_for
        self.ready = True
        self.supports_vision = True
        self.error = None

    def model_for(self, kind: str) -> str:
        if self._model_for:
            return self._model_for(kind)
        return "default"

    def chat(self, kind: str, messages: List[Dict[str, Any]], max_tokens: int = 512,
             temperature: float = 0.1) -> str:
        url = _chat_completions_url(self.base_url)
        headers = {"Content-Type": "application/json"}
        if self.api_key:
            headers["Authorization"] = "Bearer " + self.api_key
        body: Dict[str, Any] = {
            "model": self.model_for(kind),
            "messages": messages,
            "temperature": temperature,
            "max_tokens": max_tokens,
            "stream": False,
        }
        # Ask for strict JSON on agent turns so small local models keep the schema.
        if kind in ("vision", "fast", "planner"):
            body["response_format"] = {"type": "json_object"}
        timeout = httpx.Timeout(connect=10.0, read=240.0, write=30.0, pool=10.0)
        with httpx.Client(timeout=timeout) as client:
            resp = client.post(url, headers=headers, json=body)
        if resp.status_code >= 400:
            detail = resp.text[:300]
            raise RuntimeError("{} returned HTTP {}: {}".format(self.name, resp.status_code, detail))
        data = resp.json()
        try:
            content = data["choices"][0]["message"]["content"]
        except (KeyError, IndexError, TypeError):
            raise RuntimeError("{} returned an unexpected response".format(self.name))
        if isinstance(content, list):
            # Some servers return content parts.
            content = "".join(str(p.get("text", "")) for p in content if isinstance(p, dict))
        return str(content or "")


# ---------------------------------------------------------------------------
# Ollama
# ---------------------------------------------------------------------------

class OllamaBackend(OpenAICompatBackend):
    def __init__(self, base_url: str, vision_model: str, text_model: str) -> None:
        self.vision_model = vision_model
        self.text_model = text_model
        self.root_url = base_url.rstrip("/")
        super().__init__(
            name="ollama",
            base_url=self.root_url + "/v1",
            model_for=self._pick_model,
        )

    def _pick_model(self, kind: str) -> str:
        # The instruct vision model also writes the short plan quickly and
        # avoids loading a second, unrelated text model on CPU.
        if kind == "planner":
            return self.vision_model
        return self.vision_model

    @staticmethod
    def _to_native_messages(messages: List[Dict[str, Any]]) -> List[Dict[str, Any]]:
        """OpenAI-style content parts (text + image_url data URIs) -> Ollama
        native messages: {"role", "content": text, "images": [base64]}."""
        out: List[Dict[str, Any]] = []
        for m in messages:
            role = str(m.get("role") or "user")
            content = m.get("content")
            texts: List[str] = []
            images: List[str] = []
            if isinstance(content, str):
                texts.append(content)
            elif isinstance(content, list):
                for part in content:
                    if not isinstance(part, dict):
                        continue
                    if part.get("type") == "text":
                        texts.append(str(part.get("text") or ""))
                    elif part.get("type") == "image_url":
                        url = part.get("image_url")
                        if isinstance(url, dict):
                            url = url.get("url")
                        if isinstance(url, str) and url:
                            images.append(_strip_data_uri(url))
            msg: Dict[str, Any] = {"role": role, "content": "\n".join(t for t in texts if t)}
            if images:
                msg["images"] = images
            out.append(msg)
        return out

    def chat(self, kind: str, messages: List[Dict[str, Any]], max_tokens: int = 512,
             temperature: float = 0.1) -> str:
        # Use the native /api/chat endpoint: it supports think=false, which the
        # OpenAI-compatible endpoint ignores for reasoning models such as
        # qwen3-vl (they otherwise spend all tokens in reasoning and return
        # an empty answer).
        body: Dict[str, Any] = {
            "model": self.model_for(kind),
            "messages": self._to_native_messages(messages),
            "stream": False,
            "think": False,
            "keep_alive": "20m",
            "options": {"temperature": temperature, "num_predict": max_tokens},
        }
        if kind in ("vision", "fast", "planner"):
            body["format"] = "json"
        timeout = httpx.Timeout(connect=10.0, read=240.0, write=30.0, pool=10.0)
        with httpx.Client(timeout=timeout) as client:
            resp = client.post(self.root_url + "/api/chat", json=body)
        if resp.status_code >= 400:
            detail = resp.text[:300]
            raise RuntimeError("ollama returned HTTP {}: {}".format(resp.status_code, detail))
        data = resp.json()
        message = data.get("message") if isinstance(data, dict) else None
        if not isinstance(message, dict):
            raise RuntimeError("ollama returned an unexpected response")
        content = message.get("content") or ""
        if not content and isinstance(message.get("thinking"), str):
            # Some models still answer with JSON inside the thinking field.
            content = message.get("thinking") or ""
        return str(content)


# ---------------------------------------------------------------------------
# llama.cpp
# ---------------------------------------------------------------------------

class LlamaCppBackend(OpenAICompatBackend):
    def __init__(self, binary: str, models_dir: Path, get_active) -> None:
        self.binary = binary
        self.models_dir = models_dir
        self._get_active = get_active
        self._proc: Optional[subprocess.Popen] = None
        self._port: Optional[int] = None
        self._loaded_id: Optional[str] = None
        self._lock = threading.RLock()
        super().__init__(name="llamacpp", base_url="http://127.0.0.1:1/v1", model_for=self._pick_model)

    # -- model files --------------------------------------------------------
    def _dir_for(self, model_id: str) -> Path:
        return self.models_dir / model_id

    def _gguf_for(self, model_id: Optional[str]) -> Optional[Path]:
        if model_id:
            d = self._dir_for(model_id)
            if d.is_dir():
                for f in sorted(d.glob("*.gguf")):
                    if not f.name.lower().startswith("mmproj"):
                        return f
        return None

    def _mmproj_for(self, gguf: Path) -> Optional[Path]:
        for f in sorted(gguf.parent.glob("*.gguf")):
            if f.name.lower().startswith("mmproj"):
                return f
        return None

    def _any_gguf(self) -> Optional[Path]:
        if not self.models_dir.is_dir():
            return None
        for f in sorted(self.models_dir.rglob("*.gguf")):
            if not f.name.lower().startswith("mmproj"):
                return f
        return None

    def _resolve_gguf(self, kind: str) -> Optional[Path]:
        active = self._get_active() or {}
        order: List[Optional[str]] = []
        if kind == "planner":
            order.append(active.get("planner"))
            # Prefer any small non-vision gguf; the active planner, else fallback.
            order.append(active.get("fast"))
        elif kind == "fast":
            order.append(active.get("fast"))
        order.append(active.get("vision"))
        order.append(None)
        seen = set()
        for mid in order:
            if mid in seen:
                continue
            seen.add(mid)
            g = self._gguf_for(mid)
            if g is not None:
                return g
        return self._any_gguf()

    def _pick_model(self, kind: str) -> str:
        g = self._resolve_gguf(kind)
        return g.name if g is not None else "default"

    # -- server lifecycle ----------------------------------------------------
    def _base(self) -> str:
        return "http://127.0.0.1:{}/v1".format(self._port)

    def _log_dir(self) -> Path:
        env = os.environ.get("SIDEKICK_LOG_DIR")
        d = Path(env).expanduser() if env else models.app_support_dir() / "logs"
        try:
            d.mkdir(parents=True, exist_ok=True)
        except OSError:
            d = Path(os.environ.get("TMPDIR", "/tmp"))
        return d

    def _stop_server(self) -> None:
        if self._proc is not None:
            try:
                self._proc.terminate()
                self._proc.wait(timeout=8)
            except Exception:  # noqa: BLE001
                try:
                    self._proc.kill()
                except Exception:  # noqa: BLE001
                    pass
            self._proc = None
        self._port = None
        self._loaded_id = None

    def ensure_server(self, kind: str) -> str:
        with self._lock:
            gguf = self._resolve_gguf(kind)
            if gguf is None:
                raise RuntimeError("No GGUF model file found in {}".format(self.models_dir))
            model_id = gguf.parent.name
            # Planner and vision may map to the same file; reuse a running server.
            if self._proc is not None and self._proc.poll() is None and self._loaded_id == model_id:
                return self._base()
            self._stop_server()

            port = _free_port()
            threads = str(max(2, (os.cpu_count() or 4) - 2))
            args = [
                self.binary,
                "-m", str(gguf),
                "--host", "127.0.0.1",
                "--port", str(port),
                "-c", os.environ.get("SIDEKICK_LLAMA_CTX", "8192"),
                "--threads", threads,
            ]
            mmproj = self._mmproj_for(gguf)
            if mmproj is not None:
                args += ["--mmproj", str(mmproj)]
            extra = os.environ.get("SIDEKICK_LLAMA_ARGS", "").strip()
            if extra:
                args += extra.split()

            log_path = self._log_dir() / "llama-server.log"
            log = open(log_path, "ab")
            try:
                log.write(("\n[{}] starting: {}\n".format(time.strftime("%F %T"), " ".join(args))).encode())
                log.flush()
                self._proc = subprocess.Popen(
                    args,
                    stdout=log,
                    stderr=subprocess.STDOUT,
                    stdin=subprocess.DEVNULL,
                    start_new_session=True,
                )
            except OSError as exc:
                raise RuntimeError("Could not start llama-server: {}".format(exc))
            finally:
                log.close()
            self._port = port
            self._loaded_id = model_id

            deadline = time.time() + float(os.environ.get("SIDEKICK_LLAMA_START_TIMEOUT", "180"))
            health_url = "http://127.0.0.1:{}/health".format(port)
            last_err = ""
            while time.time() < deadline:
                if self._proc.poll() is not None:
                    raise RuntimeError(
                        "llama-server exited with code {}. See {}".format(self._proc.returncode, log_path)
                    )
                try:
                    r = httpx.get(health_url, timeout=1.0)
                    if r.status_code == 200:
                        self.base_url = self._base()
                        return self.base_url
                    last_err = "HTTP {}".format(r.status_code)
                except Exception as exc:  # noqa: BLE001
                    last_err = str(exc)
                time.sleep(0.5)
            self._stop_server()
            raise RuntimeError("llama-server did not get ready in time: {}".format(last_err))

    def chat(self, kind: str, messages: List[Dict[str, Any]], max_tokens: int = 512,
             temperature: float = 0.1) -> str:
        self.ensure_server(kind)
        # The server is already loaded with one model; send its file name.
        g = self._resolve_gguf(kind)
        self._model_for = (lambda _k: g.name if g is not None else "default")
        return super().chat(kind, messages, max_tokens=max_tokens, temperature=temperature)

    def unload(self) -> None:
        with self._lock:
            self._stop_server()


# ---------------------------------------------------------------------------
# MLX (Apple Silicon only, optional dependency)
# ---------------------------------------------------------------------------

def _mlx_messages_to_inputs(messages: List[Dict[str, Any]]) -> tuple:
    from PIL import Image

    texts: List[str] = []
    images: List[Any] = []
    for msg in messages:
        content = msg.get("content")
        if isinstance(content, str):
            texts.append(content)
            continue
        if not isinstance(content, list):
            continue
        for part in content:
            if not isinstance(part, dict):
                continue
            if part.get("type") == "text":
                texts.append(str(part.get("text") or ""))
            elif part.get("type") == "image_url":
                url = str((part.get("image_url") or {}).get("url") or "")
                if url:
                    try:
                        raw = base64.b64decode(_strip_data_uri(url))
                        images.append(Image.open(io.BytesIO(raw)).convert("RGB"))
                    except Exception:  # noqa: BLE001
                        pass
    prompt = "\n\n".join(texts)
    return prompt, (images or None)


class MlxBackend(BaseBackend):
    """Experimental in-process MLX vision model (Apple Silicon only)."""

    name = "mlx"
    supports_vision = True

    def __init__(self, models_dir: Path) -> None:
        self.models_dir = models_dir
        self.ready = True
        self.error = None
        self._lock = threading.RLock()
        self._loaded_path: Optional[str] = None
        self._model = None
        self._processor = None

    def _model_path(self, kind: str) -> Optional[Path]:
        kind = "vision" if kind == "fast" else kind
        for sub in sorted(self.models_dir.iterdir()) if self.models_dir.is_dir() else []:
            if sub.is_dir() and (sub / "config.json").is_file():
                # Prefer folders whose name hints at the requested kind.
                return sub
        return None

    def chat(self, kind: str, messages: List[Dict[str, Any]], max_tokens: int = 512,
             temperature: float = 0.1) -> str:
        with self._lock:
            path = self._model_path(kind)
            if path is None:
                raise RuntimeError("No MLX model folder found in {}".format(self.models_dir))
            import mlx_vlm  # type: ignore

            if self._loaded_path != str(path):
                self._model, self._processor = mlx_vlm.load(str(path))
                self._loaded_path = str(path)
            prompt, images = _mlx_messages_to_inputs(messages)
            out = mlx_vlm.generate(
                self._model,
                self._processor,
                prompt,
                image=images,
                max_tokens=max_tokens,
                temperature=temperature,
                verbose=False,
            )
            if hasattr(out, "text"):
                return str(out.text)
            return str(out)

    def unload(self) -> None:
        with self._lock:
            self._model = None
            self._processor = None
            self._loaded_path = None


# ---------------------------------------------------------------------------
# Engine: detection, settings, chat routing
# ---------------------------------------------------------------------------

class Engine:
    def __init__(self) -> None:
        self._lock = threading.RLock()
        self._backend: BaseBackend = BaseBackend()
        self._detected = False
        self._errors: List[str] = []
        self._active: Dict[str, str] = models.default_active()
        self._cloud: Dict[str, Any] = {}
        # Explicit cloud config pushed by the app (keys in memory only).
        # None means "not configured"; {"active": False} turns cloud off again.
        self._cloud_cfg: Optional[Dict[str, Any]] = None

    # -- configuration -------------------------------------------------------
    def configure(self, active: Optional[Dict[str, str]] = None,
                  cloud: Optional[Dict[str, Any]] = None) -> None:
        with self._lock:
            if active:
                merged = models.default_active()
                merged.update({k: v for k, v in active.items() if k in models.KINDS and v})
                self._active = merged
            if cloud is not None:
                self._cloud = dict(cloud)
            self._detected = False

    def set_cloud(self, cfg: Dict[str, Any]) -> None:
        """Apply the cloud config from the app (active flag, provider, keys).
        Keys stay in memory and are never logged or written to disk."""
        with self._lock:
            self._cloud_cfg = dict(cfg) if isinstance(cfg, dict) else {}
        self.detect()

    def take_note(self) -> Optional[str]:
        """Last key-fallback note from the active backend (e.g. key 1 -> key 2)."""
        try:
            b = self.backend
        except Exception:  # noqa: BLE001
            return None
        fn = getattr(b, "take_note", None)
        if callable(fn):
            try:
                return fn()
            except Exception:  # noqa: BLE001
                return None
        return None

    def _cloud_from_cfg(self, cfg: Dict[str, Any]):
        provider = cloud_mod.get_provider(str(cfg.get("provider") or ""))
        if provider is None:
            b = BaseBackend()
            b.name = "cloud"
            b.ready = False
            b.error = "Cloud mode is on but the provider is unknown."
            return b
        keys = [
            k for k in (cfg.get("keys") or [])
            if isinstance(k, dict) and str(k.get("key") or "").strip()
        ]
        model = str(cfg.get("model") or "").strip() or cloud_mod.default_model(provider)
        try:
            base = cloud_mod.resolve_base_url(provider, str(cfg.get("base_url") or ""))
        except cloud_mod.CloudConfigError as exc:
            b = BaseBackend()
            b.name = "cloud"
            b.ready = False
            b.error = str(exc)
            return b
        return cloud_mod.CloudMultiBackend(provider, model, keys, base_url=base)

    def set_active(self, active: Dict[str, str]) -> None:
        with self._lock:
            self._active = dict(active)

    def active(self) -> Dict[str, str]:
        return dict(self._active)

    def cloud_config(self) -> Dict[str, str]:
        cfg = dict(self._cloud or {})
        base = os.environ.get("SIDEKICK_CLOUD_BASE_URL") or str(cfg.get("base_url") or "")
        key = os.environ.get("SIDEKICK_CLOUD_API_KEY") or str(cfg.get("api_key") or "")
        model = os.environ.get("SIDEKICK_CLOUD_MODEL") or str(cfg.get("model") or "")
        return {"base_url": base.strip(), "api_key": key.strip(), "model": model.strip()}

    # -- detection -----------------------------------------------------------
    @property
    def backend(self) -> BaseBackend:
        self.ensure()
        return self._backend

    @property
    def ready(self) -> bool:
        self.ensure()
        return bool(self._backend.ready)

    @property
    def is_mock(self) -> bool:
        return os.environ.get("SIDEKICK_MOCK") == "1" or self.backend.name == "mock"

    def info(self) -> Dict[str, Any]:
        b = self.backend
        return {"name": b.name, "ready": bool(b.ready), "error": b.error}

    def ensure(self) -> None:
        if not self._detected:
            self.detect()

    def detect(self) -> BaseBackend:
        with self._lock:
            self._errors = []
            if os.environ.get("SIDEKICK_MOCK") == "1":
                self._backend = MockBackend()
                self._detected = True
                return self._backend

            # Cloud mode picked in the app wins over local backends.
            cfg = self._cloud_cfg
            if isinstance(cfg, dict) and cfg.get("active"):
                b = self._cloud_from_cfg(cfg)
                self._backend = b
                self._detected = True
                return b

            override = os.environ.get("SIDEKICK_BACKEND", "").strip().lower()
            all_names = ["llamacpp", "ollama", "mlx", "cloud"]
            order = [override] if override in all_names + ["mock"] else all_names
            for name in order:
                backend = self._try_backend(name)
                if backend is not None and backend.ready:
                    self._backend = backend
                    self._detected = True
                    return backend

            if os.environ.get("SIDEKICK_ALLOW_MOCK") == "1":
                self._backend = MockBackend()
                self._detected = True
                return self._backend

            msg = "No model runner is ready. " + (
                " ".join(self._errors) if self._errors else ""
            ) + " Install llama.cpp or Ollama with a vision model, or add a free cloud key in Settings."
            b = BaseBackend()
            b.name = "none"
            b.ready = False
            b.error = msg.strip()
            self._backend = b
            self._detected = True
            return b

    def _try_backend(self, name: str) -> Optional[BaseBackend]:
        if name == "mock":
            return MockBackend()
        if name == "llamacpp":
            return self._try_llamacpp()
        if name == "ollama":
            return self._try_ollama()
        if name == "mlx":
            return self._try_mlx()
        if name == "cloud":
            return self._try_cloud()
        return None

    def _try_llamacpp(self) -> Optional[BaseBackend]:
        binary = os.environ.get("SIDEKICK_LLAMA_SERVER", "").strip()
        if not binary:
            binary = shutil.which("llama-server") or ""
        if not binary:
            candidate = models.app_support_dir() / "bin" / "llama-server"
            if candidate.is_file() and os.access(str(candidate), os.X_OK):
                binary = str(candidate)
        if not binary or not Path(binary).is_file():
            self._errors.append("llama-server binary not found.")
            return None
        mdir = models.models_dir()
        has_gguf = mdir.is_dir() and any(
            not f.name.lower().startswith("mmproj") for f in mdir.rglob("*.gguf")
        )
        if not has_gguf:
            self._errors.append("No GGUF model is downloaded ({}).".format(mdir))
            return None
        return LlamaCppBackend(binary, mdir, self.active)

    def _try_ollama(self) -> Optional[BaseBackend]:
        base = os.environ.get("SIDEKICK_OLLAMA_URL", "http://127.0.0.1:11434").rstrip("/")
        try:
            r = httpx.get(base + "/api/tags", timeout=0.8)
            names = [str(m.get("name") or "") for m in r.json().get("models", [])]
        except Exception:  # noqa: BLE001
            self._errors.append("Ollama is not running at {}.".format(base))
            return None
        # Honor the local model the user picked when Ollama has that tag
        # (qwen3-vl-8b -> qwen3-vl:8b, qwen3-vl-4b -> qwen3-vl:4b).
        vision = None
        wanted_tag = models.ollama_tag_for(str(self._active.get("vision") or ""))
        if wanted_tag:
            for n in names:
                if models.ollama_name_matches(n, wanted_tag):
                    vision = n
                    break
        # Otherwise prefer non-thinking GUI/CUA vision models. Plain qwen3-vl
        # tags are thinking builds that ignore think=false and take minutes on
        # CPU, so only use them when no instruct tag is installed.
        preferred = ("qwen3-vl", "qwen2.5vl", "qwen2.5-vl", "gemma4", "gemma3", "llava", "minicpm", "pixtral")
        text = None
        if vision is None:
            for tag in ("qwen3-vl:4b-instruct", "qwen3-vl:2b-instruct", "qwen3-vl:8b-instruct"):
                for n in names:
                    if models.ollama_name_matches(n, tag):
                        vision = n
                        break
                if vision is not None:
                    break
        if vision is None:
            for pref in preferred:
                for n in names:
                    low = n.lower()
                    if pref in low and not ("qwen3-vl" in low and "-instruct" not in low):
                        vision = n
                        break
                if vision is not None:
                    break
        if vision is None:
            for pref in ("qwen3-vl:4b",) + preferred:
                for n in names:
                    if pref in n.lower():
                        vision = n
                        break
                if vision is not None:
                    break
        if vision is None:
            for n in names:
                if any(w in n.lower() for w in VISION_WORDS):
                    vision = n
                    break
        for n in names:
            low = n.lower()
            if not any(w in low for w in ("moondream", "llava", "vision", "vl", "minicpm", "pixtral")):
                text = n
                break
        if vision is None:
            self._errors.append(
                "Ollama is running but has no vision model. Run: ollama pull moondream"
            )
            return None
        return OllamaBackend(base, vision, text or vision)

    def _try_mlx(self) -> Optional[BaseBackend]:
        if platform.system() != "Darwin" or platform.machine() != "arm64":
            self._errors.append("MLX needs an Apple Silicon Mac.")
            return None
        if importlib.util.find_spec("mlx_vlm") is None:
            self._errors.append("MLX backend needs mlx-vlm (requirements-optional.txt).")
            return None
        mdir = models.models_dir()
        has_model = mdir.is_dir() and any(
            sub.is_dir() and (sub / "config.json").is_file() for sub in mdir.iterdir()
        )
        if not has_model:
            self._errors.append("No MLX model folder is installed.")
            return None
        return MlxBackend(mdir)

    def _try_cloud(self) -> Optional[BaseBackend]:
        cfg = self.cloud_config()
        if not (cfg["base_url"] and cfg["api_key"] and cfg["model"]):
            return None  # No key: not an error, cloud is optional.
        if not cfg["base_url"].lower().startswith(("http://127.0.0.1", "http://localhost", "https://")):
            self._errors.append("Cloud base URL must start with https://")
            return None
        b = OpenAICompatBackend(
            name="cloud",
            base_url=cfg["base_url"],
            api_key=cfg["api_key"],
            model_for=lambda _kind: cfg["model"],
        )
        return b

    # -- chat ----------------------------------------------------------------
    def chat(self, kind: str, messages: List[Dict[str, Any]], max_tokens: int = 512,
             temperature: float = 0.1) -> str:
        b = self.backend
        if not b.ready:
            raise RuntimeError(b.error or "No model backend is ready")
        return b.chat(kind, messages, max_tokens=max_tokens, temperature=temperature)

    def unload(self) -> None:
        try:
            self.backend.unload()
        except Exception:  # noqa: BLE001
            pass


# ---------------------------------------------------------------------------
# Deterministic mock responses (used in tests and mock mode)
# ---------------------------------------------------------------------------

def mock_act(payload: Dict[str, Any]) -> Dict[str, Any]:
    mode = str(payload.get("mode") or "act")
    history = payload.get("history") or []
    if mode == "teach":
        return {
            "action": "annotate",
            "annotation": {"kind": "box", "x": 400, "y": 400, "x2": 520, "y2": 480,
                           "text": "Click here (mock)"},
            "say": "Mock teach step: look here.",
        }
    if history:
        return {"action": "done", "say": "Mock backend: task complete."}
    return {"action": "click", "x": 500, "y": 500, "say": "Mock backend: click the center of the screen."}


def mock_plan(goal: str) -> Dict[str, Any]:
    g = (goal or "").strip() or "Do the task."
    parts = [p.strip() for p in re.split(r"(?:;|\n|, then | and then | then | and )", g) if p.strip()]
    steps: List[Dict[str, Any]] = []
    for p in parts[:6]:
        title = p[0].upper() + p[1:] if p else p
        steps.append({"id": len(steps) + 1, "title": title[:140]})
    if not steps:
        steps = [{"id": 1, "title": g[:140]}]
    return {"summary": "Mock plan: " + g[:180], "steps": steps}


def mock_verify() -> Dict[str, Any]:
    return {"done": True, "reason": "Mock verify: assumed done."}
