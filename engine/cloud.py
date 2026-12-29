"""Cloud providers (own key only), key fallback, and live key tests.

See docs/CONTRACTS.md (v0.2 add-on). Provider facts were checked against the
providers' public docs on December 28, 2026. No key is built in, shipped, or
saved by this module. Keys stay in memory only and leave the Mac only in the
HTTPS request to the provider's own API address.
"""
from __future__ import annotations

import base64
import json
import struct
import threading
import time
import zlib
from typing import Any, Callable, Dict, List, Optional, Tuple

import httpx

GEMINI_DATA_WARNING = (
    "Warning: on the free tier, Google may use your prompts and screen images to improve "
    "its products. That matters because the images are your screen."
)

GEMINI_QUOTA_NOTE = (
    "Gemini free limits are counted per Google project. Two keys from the same project "
    "share one limit, so backups will not add quota. To get more free use, each key needs "
    "its own project in Google AI Studio."
)

PROVIDERS: List[Dict[str, Any]] = [
    {
        "id": "gemini",
        "label": "Google Gemini",
        "short": "Gemini",
        "key_url": "https://aistudio.google.com/apikey",
        "docs_url": "https://ai.google.dev/gemini-api/docs/computer-use",
        "base_url": "https://generativelanguage.googleapis.com/v1beta/openai",
        "models": [
            {"id": "gemini-3.8-flash", "label": "Gemini 3.8 Flash", "recommended": True},
            {"id": "gemini-3.6-flash", "label": "Gemini 3.6 Flash"},
            {"id": "gemini-3.5-flash-lite", "label": "Gemini 3.5 Flash-Lite"},
            {"id": "gemini-3.1-flash-lite", "label": "Gemini 3.1 Flash-Lite"},
        ],
        "model_editable": True,
        "model_placeholder": "gemini-3.8-flash",
        "vision": {
            "images": True,
            "verified": "docs",
            "note": "Gemini models take images natively (checked in Google's API docs, Dec 28, 2026).",
        },
        "screen_control": {
            "supported": True,
            "how": "json_prompt",
            "note": "Sidekick sends the screen image and asks for one JSON action. Google also has a native Computer Use tool for Gemini 3.8 Flash.",
        },
        "free_tier": {
            "available": True,
            "note": "Yes. No card. Limits are per Google project and are shown in Google AI Studio.",
        },
        "data_warning": GEMINI_DATA_WARNING,
        "quota_scope": "project",
        "quota_note": GEMINI_QUOTA_NOTE,
        "custom": False,
    },
    {
        "id": "groq",
        "label": "Groq",
        "short": "Groq",
        "key_url": "https://console.groq.com/keys",
        "docs_url": "https://console.groq.com/docs/vision",
        "base_url": "https://api.groq.com/openai/v1",
        "models": [
            {"id": "qwen/qwen3.8-27b", "label": "Qwen3.8 27B (vision)", "recommended": True},
        ],
        "model_editable": True,
        "model_placeholder": "qwen/qwen3.8-27b",
        "vision": {
            "images": True,
            "verified": "docs",
            "note": "Groq docs list qwen/qwen3.8-27b with image input: up to 3 images per request, about 2,048 tokens per image.",
        },
        "screen_control": {
            "supported": True,
            "how": "json_prompt",
            "note": "Images plus the JSON action prompt. Groq lists JSON mode and tool use for this model.",
        },
        "free_tier": {
            "available": True,
            "note": "Yes, with small limits (reports range from 10 to 30 requests a minute and 100 to 1,000 a day). One image uses about 2,048 tokens, so limits run out fast. Limits change; check the Groq Console.",
        },
        "data_warning": "",
        "quota_scope": "account",
        "quota_note": "",
        "custom": False,
    },
    {
        "id": "openai",
        "label": "OpenAI (API key)",
        "short": "OpenAI",
        "key_url": "https://platform.openai.com/api-keys",
        "docs_url": "https://developers.openai.com/api/docs/guides/images-vision",
        "base_url": "https://api.openai.com/v1",
        "models": [],
        "model_editable": True,
        "model_placeholder": "gpt-6",
        "vision": {
            "images": True,
            "verified": "docs",
            "note": "OpenAI's docs show image input (PNG, JPEG, data URLs) for vision models, and a computer-use tool in the Responses API. Sidekick sends screenshots through Chat Completions with a JSON prompt, so run Test key to check your model.",
        },
        "screen_control": {
            "supported": True,
            "how": "responses_tool",
            "note": "OpenAI's computer-use tool lives in the Responses API. Sidekick v0.1 does not use that tool yet; it sends screen images to Chat Completions and asks for one JSON action.",
        },
        "free_tier": {
            "available": False,
            "note": "No free API tier. Needs paid API credits. A ChatGPT or Codex subscription does not give you an API key, and Codex sign-in tokens are not supported.",
        },
        "data_warning": "",
        "quota_scope": "account",
        "quota_note": "",
        "custom": False,
    },
    {
        "id": "openrouter",
        "label": "OpenRouter",
        "short": "OpenRouter",
        "key_url": "https://openrouter.ai/settings/keys",
        "docs_url": "https://openrouter.ai/docs/features/vision",
        "base_url": "https://openrouter.ai/api/v1",
        "models": [
            {"id": "nvidia/nemotron-3.5-super-vl:free", "label": "Nemotron 3.5 Super VL (free)", "recommended": True},
            {"id": "google/gemma-4-31b-it:free", "label": "Gemma 4 31B (free)"},
            {"id": "google/gemma-4-26b-a4b-it:free", "label": "Gemma 4 26B A4B (free)"},
            {"id": "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free", "label": "Nemotron 3 Nano Omni (free)"},
            {"id": "particle-ai/particle-1:free", "label": "Particle-1 (free)"},
        ],
        "model_editable": True,
        "model_placeholder": "nvidia/nemotron-3.5-super-vl:free",
        "vision": {
            "images": True,
            "verified": "docs",
            "note": "OpenRouter accepts image data URLs for multimodal models. Free models that take images rotate; the app lists the ones seen on Dec 28, 2026.",
        },
        "screen_control": {
            "supported": True,
            "how": "json_prompt",
            "note": "Images plus the JSON action prompt. JSON quality depends on the free model.",
        },
        "free_tier": {
            "available": True,
            "note": "Yes for models marked :free: 20 requests a minute and 50 a day across all free models (1,000 a day after buying 10 credits). Free models rotate.",
        },
        "data_warning": "",
        "quota_scope": "account",
        "quota_note": "",
        "custom": False,
    },
    {
        "id": "custom",
        "label": "Other (OpenAI-compatible)",
        "short": "Custom",
        "key_url": "",
        "docs_url": "",
        "base_url": "",
        "models": [],
        "model_editable": True,
        "model_placeholder": "model name",
        "vision": {
            "images": None,
            "verified": "unknown",
            "note": "Depends on the service. Run Test key to check if it accepts screen images.",
        },
        "screen_control": {
            "supported": None,
            "how": "json_prompt",
            "note": "Sidekick sends OpenAI-style chat requests with an image data URL and asks for one JSON action.",
        },
        "free_tier": {
            "available": None,
            "note": "Depends on the service. Sidekick never pays for anything.",
        },
        "data_warning": "",
        "quota_scope": "unknown",
        "quota_note": "",
        "custom": True,
    },
]

_BY_ID: Dict[str, Dict[str, Any]] = {p["id"]: p for p in PROVIDERS}


class CloudConfigError(ValueError):
    pass


class CloudRequestError(RuntimeError):
    """A request the provider rejected in a way another key cannot fix."""


def providers_payload() -> Dict[str, Any]:
    return {"providers": [dict(p) for p in PROVIDERS]}


def get_provider(provider_id: str) -> Optional[Dict[str, Any]]:
    return _BY_ID.get((provider_id or "").strip().lower())


def default_model(provider: Dict[str, Any]) -> str:
    models = provider.get("models") or []
    for m in models:
        if m.get("recommended"):
            return str(m.get("id") or "")
    return str(models[0].get("id") or "") if models else ""


def resolve_base_url(provider: Dict[str, Any], base_url: str = "") -> str:
    """Base URL for a provider. Known providers always use their own address so
    a key can only ever be sent to the provider it belongs to."""
    if provider.get("custom"):
        base = (base_url or "").strip().rstrip("/")
        if not base:
            raise CloudConfigError("Enter the base URL for the OpenAI-compatible service.")
        low = base.lower()
        if not (low.startswith("https://") or low.startswith("http://127.0.0.1") or low.startswith("http://localhost")):
            raise CloudConfigError("Base URL must start with https:// (or point to localhost).")
        return base
    return str(provider.get("base_url") or "").rstrip("/")


def _chat_url(base: str) -> str:
    base = (base or "").rstrip("/")
    if base.endswith("/chat/completions"):
        return base
    return base + "/chat/completions"


# ---------------------------------------------------------------------------
# Test image (32x32 solid red PNG, built without third-party tools)
# ---------------------------------------------------------------------------

_TEST_PNG: Optional[str] = None


def test_image_b64() -> str:
    global _TEST_PNG
    if _TEST_PNG is None:
        w = h = 32
        rgb = bytes((216, 28, 36))
        raw = b"".join(b"\x00" + rgb * w for _ in range(h))

        def chunk(tag: bytes, data: bytes) -> bytes:
            return (
                struct.pack(">I", len(data))
                + tag
                + data
                + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
            )

        png = (
            b"\x89PNG\r\n\x1a\n"
            + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw))
            + chunk(b"IEND", b"")
        )
        _TEST_PNG = base64.b64encode(png).decode("ascii")
    return _TEST_PNG


# ---------------------------------------------------------------------------
# HTTP helpers (monkeypatched in tests)
# ---------------------------------------------------------------------------

def http_post(url: str, headers: Dict[str, str], body: Dict[str, Any], timeout: float = 120.0) -> Tuple[int, str]:
    limits = httpx.Timeout(connect=10.0, read=timeout, write=30.0, pool=10.0)
    with httpx.Client(timeout=limits) as client:
        resp = client.post(url, headers=headers, json=body)
        return int(resp.status_code), resp.text


def http_get(url: str, headers: Dict[str, str], timeout: float = 20.0) -> Tuple[int, str]:
    limits = httpx.Timeout(connect=8.0, read=timeout, write=15.0, pool=10.0)
    with httpx.Client(timeout=limits) as client:
        resp = client.get(url, headers=headers)
        return int(resp.status_code), resp.text


# ---------------------------------------------------------------------------
# Error classification and plain-word notes
# ---------------------------------------------------------------------------

_QUOTA_WORDS = (
    "quota",
    "resource_exhausted",
    "billing",
    "credit",
    "insufficient_quota",
    "exceeded your current quota",
    "limit exceeded",
)
_RATE_WORDS = ("rate limit", "rate_limit", "too many requests", "requests per")
# Some providers (Gemini in particular) report a bad key as HTTP 400, not 401.
_AUTH_WORDS = (
    "api key not valid",
    "api_key_invalid",
    "invalid api key",
    "invalid_api_key",
    "incorrect api key",
    "api key expired",
    "invalid x-api-key",
    "invalid authentication",
)


def classify_status(status: int, body: str = "") -> str:
    text = (body or "").lower()
    if status in (401, 403):
        return "auth"
    if status == 402:
        return "quota"
    if status == 429:
        if any(w in text for w in _QUOTA_WORDS):
            return "quota"
        return "rate_limit"
    if status == 404:
        return "not_found"
    if status >= 500:
        return "server"
    if status in (400, 422):
        if any(w in text for w in _AUTH_WORDS):
            return "auth"
        if any(w in text for w in _RATE_WORDS):
            return "rate_limit"
        if any(w in text for w in _QUOTA_WORDS):
            return "quota"
        return "bad_request"
    return "unknown"


def is_retryable(kind: str) -> bool:
    return kind in ("auth", "quota", "rate_limit", "server", "network", "unknown")


def failure_phrase(kind: str) -> str:
    if kind in ("quota", "rate_limit"):
        return "hit its limit"
    if kind == "auth":
        return "failed: invalid key"
    if kind == "server":
        return "failed: server error"
    if kind == "network":
        return "failed: no answer"
    return "failed"


def _safe_error(exc: BaseException) -> str:
    msg = " ".join(str(exc).split())
    return msg[:120] if msg else exc.__class__.__name__


def _provider_error_text(status: int, body: str) -> str:
    """Short, readable error text from a provider. Never includes request headers."""
    text = (body or "").strip()
    detail = ""
    try:
        data = json.loads(text)
        if isinstance(data, dict):
            err = data.get("error")
            if isinstance(err, dict):
                detail = str(err.get("message") or err.get("status") or err.get("type") or "")
            elif isinstance(err, str):
                detail = err
            if not detail:
                detail = str(data.get("message") or data.get("detail") or "")
    except Exception:  # noqa: BLE001
        detail = text
    detail = " ".join(detail.split())
    if not detail:
        detail = "HTTP {}".format(status)
    return detail[:180]


# ---------------------------------------------------------------------------
# Multi-key cloud backend
# ---------------------------------------------------------------------------

class CloudMultiBackend:
    """OpenAI-compatible cloud backend with ordered key fallback.

    `keys` is the ordered list of enabled keys: [{"id", "name", "key"}, ...].
    On quota, rate limit, invalid key, server or network errors the next key is
    tried. A human-readable `note` is kept for the next response so the app can
    show e.g. "Gemini key 1 hit its limit, using key 2."
    """

    name = "cloud"
    supports_vision = True

    def __init__(
        self,
        provider: Dict[str, Any],
        model: str,
        keys: List[Dict[str, Any]],
        base_url: str = "",
        post: Optional[Callable[..., Tuple[int, str]]] = None,
        timeout: float = 120.0,
    ) -> None:
        self.provider = provider
        self.short = str(provider.get("short") or provider.get("label") or provider.get("id"))
        self.model = (model or "").strip()
        self.base_url = (base_url or str(provider.get("base_url") or "")).rstrip("/")
        self.keys = [k for k in (keys or []) if isinstance(k, dict) and str(k.get("key") or "").strip()]
        self.ready = bool(self.keys) and bool(self.model) and bool(self.base_url)
        self.error: Optional[str] = None
        if not self.keys:
            self.error = "Cloud mode is on but no enabled key is set for {}.".format(self.short)
        elif not self.model:
            self.error = "Cloud mode is on but no model is chosen for {}.".format(self.short)
        elif not self.base_url:
            self.error = "Cloud mode is on but the base URL for {} is missing.".format(self.short)
        self.supports_vision = True
        self._post = post or http_post
        self._timeout = timeout
        self._note: Optional[str] = None
        self._lock = threading.Lock()

    # -- helpers -------------------------------------------------------------
    def take_note(self) -> Optional[str]:
        with self._lock:
            note = self._note
            self._note = None
            return note

    def _set_note(self, note: Optional[str]) -> None:
        with self._lock:
            self._note = note

    def _headers(self, key: str) -> Dict[str, str]:
        headers = {"Content-Type": "application/json", "Authorization": "Bearer " + key}
        if self.provider.get("id") == "openrouter":
            headers["X-Title"] = "Sidekick"
            headers["HTTP-Referer"] = "https://github.com/landonring/sidekick"
        return headers

    def _body(self, messages: List[Dict[str, Any]], max_tokens: int, temperature: float) -> Dict[str, Any]:
        body: Dict[str, Any] = {"model": self.model, "messages": messages, "stream": False}
        if self.provider.get("id") == "openai":
            # Newer OpenAI reasoning models reject max_tokens and custom temperature.
            body["max_completion_tokens"] = max(256, int(max_tokens))
        else:
            body["max_tokens"] = int(max_tokens)
            body["temperature"] = temperature
        return body

    @staticmethod
    def _extract_content(text: str) -> str:
        data = json.loads(text)
        choices = data.get("choices") or []
        if not choices:
            raise ValueError("no choices")
        message = choices[0].get("message") or {}
        content = message.get("content")
        if isinstance(content, list):
            content = "".join(str(p.get("text", "")) for p in content if isinstance(p, dict))
        return str(content or "")

    # -- chat with fallback ----------------------------------------------------
    def chat(
        self,
        kind: str,
        messages: List[Dict[str, Any]],
        max_tokens: int = 512,
        temperature: float = 0.1,
    ) -> str:
        if not self.ready:
            raise RuntimeError(self.error or "Cloud backend is not ready.")
        url = _chat_url(self.base_url)
        total = len(self.keys)
        notes: List[str] = []
        last_detail = ""
        self._note = None

        for idx, key_info in enumerate(self.keys, start=1):
            key = str(key_info.get("key") or "").strip()
            # The app sends the key's number in the visible list ("key 2"), so
            # notes match the names the user sees even with keys turned off.
            label = str(key_info.get("label") or "").strip() or "key {}".format(idx)
            try:
                status, text = self._post(url, self._headers(key), self._body(messages, max_tokens, temperature), self._timeout)
                status = int(status)
            except Exception as exc:  # noqa: BLE001
                last_detail = _safe_error(exc)
                notes.append("{} {} {}.".format(self.short, label, failure_phrase("network")))
                continue

            if 200 <= status < 300:
                try:
                    content = self._extract_content(text)
                except Exception:  # noqa: BLE001
                    last_detail = "The provider sent an answer Sidekick could not read."
                    notes.append("{} {} failed: bad answer.".format(self.short, label))
                    continue
                if notes:
                    if len(notes) == 1:
                        note = notes[0].rstrip(".") + ", using {}.".format(label)
                    else:
                        note = " ".join(notes) + " Using {}.".format(label)
                    self._set_note(note)
                return content

            err_kind = classify_status(status, text)
            if not is_retryable(err_kind):
                detail = _provider_error_text(status, text).rstrip(".")
                self._set_note("{} {} failed: {}.".format(self.short, label, detail[:100]))
                raise CloudRequestError(
                    "{} returned HTTP {}: {}".format(self.short, status, detail)
                )
            notes.append("{} {} {}.".format(self.short, label, failure_phrase(err_kind)))
            last_detail = "HTTP {} ({})".format(status, err_kind)

        if total == 0:
            self._set_note("No enabled {} keys.".format(self.short))
            raise RuntimeError("No enabled {} keys.".format(self.short))
        summary = " ".join(notes)
        self._set_note("All {} {} keys failed. {}".format(total, self.short, summary).strip())
        raise RuntimeError("All {} {} keys failed. {}".format(total, self.short, last_detail or summary))


# ---------------------------------------------------------------------------
# Live key test and model listing
# ---------------------------------------------------------------------------

def _extract_any_answer(text: str) -> str:
    data = json.loads(text)
    choices = data.get("choices") or []
    if not choices:
        raise ValueError("no choices")
    message = choices[0].get("message") or {}
    content = message.get("content")
    if isinstance(content, list):
        content = "".join(str(p.get("text", "")) for p in content if isinstance(p, dict))
    answer = str(content or "").strip()
    if not answer and isinstance(message.get("reasoning"), str):
        answer = str(message.get("reasoning") or "").strip()
    return answer


def test_key(payload: Dict[str, Any], post: Optional[Callable[..., Tuple[int, str]]] = None) -> Dict[str, Any]:
    """Send one tiny red test image to check key + model + image input."""
    started = time.time()

    def result(ok: bool, vision: bool, kind: str, message: str) -> Dict[str, Any]:
        return {
            "ok": bool(ok),
            "vision": bool(vision),
            "kind": kind,
            "latency_ms": int((time.time() - started) * 1000),
            "message": message,
        }

    body_in = payload if isinstance(payload, dict) else {}
    provider = get_provider(str(body_in.get("provider") or ""))
    if provider is None:
        return result(False, False, "bad_request", "Unknown provider.")
    key = str(body_in.get("key") or "").strip()
    if not key:
        return result(False, False, "auth", "No key was given.")
    try:
        base = resolve_base_url(provider, str(body_in.get("base_url") or ""))
    except CloudConfigError as exc:
        return result(False, False, "bad_request", str(exc))
    model = str(body_in.get("model") or "").strip() or default_model(provider)
    if not model:
        return result(False, False, "bad_request", "Enter a model name first.")

    body: Dict[str, Any] = {
        "model": model,
        "messages": [
            {
                "role": "user",
                "content": [
                    {
                        "type": "text",
                        "text": "This test image is one solid color. Answer with one word: red, green, or blue.",
                    },
                    {
                        "type": "image_url",
                        "image_url": {"url": "data:image/png;base64," + test_image_b64()},
                    },
                ],
            }
        ],
        "stream": False,
    }
    if provider.get("id") == "openai":
        body["max_completion_tokens"] = 300
    else:
        body["max_tokens"] = 300
        body["temperature"] = 0.0
    headers = {"Content-Type": "application/json", "Authorization": "Bearer " + key}
    if provider.get("id") == "openrouter":
        headers["X-Title"] = "Sidekick"

    runner = post or http_post
    try:
        status, text = runner(_chat_url(base), headers, body, 60.0)
        status = int(status)
    except Exception as exc:  # noqa: BLE001
        return result(False, False, "network", "Could not reach {}: {}".format(provider.get("label"), _safe_error(exc)))

    if not (200 <= status < 300):
        err_kind = classify_status(status, text)
        detail = _provider_error_text(status, text)
        if err_kind == "auth":
            message = "The provider rejected this key (HTTP {}). Check that you copied the whole key.".format(status)
        elif err_kind == "quota":
            message = "This key has no quota or credits left (HTTP {}).".format(status)
        elif err_kind == "rate_limit":
            message = "This key is over its rate limit (HTTP {}). Try again in a minute.".format(status)
        elif err_kind == "not_found":
            message = "Model '{}' was not found for this key (HTTP 404). Pick another model or fetch the model list.".format(model)
        elif err_kind == "bad_request":
            message = "The provider rejected the request (HTTP {}): {}".format(status, detail)
        elif err_kind == "server":
            message = "The provider had a server error (HTTP {}). Try again later.".format(status)
        else:
            message = "The provider answered HTTP {}: {}".format(status, detail)
        return result(False, False, err_kind, message)

    try:
        answer = _extract_any_answer(text)
    except Exception:  # noqa: BLE001
        return result(False, False, "unknown", "The provider sent an answer Sidekick could not read.")

    low = answer.lower()
    saw_red = "red" in low and "not red" not in low and "isn't red" not in low
    if saw_red:
        shown = " ".join(answer.split())[:30]
        return result(True, True, "ok", "Key works. The model saw the test image (answered: {}).".format(shown))
    shown = " ".join(answer.split())[:60]
    return result(
        True,
        False,
        "wrong_answer",
        "Key works, but the model did not name the test image color (said: '{}'). Images may not be accepted by this model. Try another model.".format(shown or "no answer"),
    )


def list_models(payload: Dict[str, Any], get: Optional[Callable[..., Tuple[int, str]]] = None) -> Dict[str, Any]:
    body_in = payload if isinstance(payload, dict) else {}
    provider = get_provider(str(body_in.get("provider") or ""))
    if provider is None:
        return {"ok": False, "models": [], "message": "Unknown provider."}
    key = str(body_in.get("key") or "").strip()
    if not key:
        return {"ok": False, "models": [], "message": "No key was given."}
    try:
        base = resolve_base_url(provider, str(body_in.get("base_url") or ""))
    except CloudConfigError as exc:
        return {"ok": False, "models": [], "message": str(exc)}
    headers = {"Authorization": "Bearer " + key, "Content-Type": "application/json"}
    if provider.get("id") == "openrouter":
        headers["X-Title"] = "Sidekick"
    runner = get or http_get
    try:
        status, text = runner(base.rstrip("/") + "/models", headers, 20.0)
        status = int(status)
    except Exception as exc:  # noqa: BLE001
        return {"ok": False, "models": [], "message": "Could not reach {}: {}".format(provider.get("label"), _safe_error(exc))}
    if not (200 <= status < 300):
        err_kind = classify_status(status, text)
        friendly = {
            "auth": "The provider rejected this key (HTTP {}).".format(status),
            "rate_limit": "Rate limit reached while listing models (HTTP {}).".format(status),
            "quota": "This key has no quota left (HTTP {}).".format(status),
        }.get(err_kind, "Could not list models (HTTP {}): {}".format(status, _provider_error_text(status, text)))
        return {"ok": False, "models": [], "message": friendly}
    try:
        data = json.loads(text)
    except Exception:  # noqa: BLE001
        return {"ok": False, "models": [], "message": "The model list was not valid JSON."}
    items: List[Any] = []
    if isinstance(data, dict):
        for field in ("data", "models"):
            if isinstance(data.get(field), list):
                items = data[field]
                break
    ids: List[str] = []
    for item in items:
        if isinstance(item, dict):
            mid = item.get("id") or item.get("name") or item.get("model") or ""
        else:
            mid = str(item)
        mid = str(mid).strip()
        if mid.startswith("models/"):
            mid = mid[len("models/"):]
        if mid and mid not in ids:
            ids.append(mid)
    ids.sort()
    return {"ok": True, "models": ids[:300], "message": "Found {} models.".format(len(ids))}
