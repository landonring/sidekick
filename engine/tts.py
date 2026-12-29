"""Text-to-speech: local Kokoro (Apache 2.0) through kokoro-onnx.

The ONNX model runs on the CPU, so no GPU is needed. The two model files are
stored in ``models/kokoro`` (under the Sidekick models folder) and are downloaded
once, only when they are missing. Kokoro is optional: when the package or the
model is missing or the model fails to load, ``status()`` and ``synthesize()``
return a clear error and the rest of the app keeps working.

Only five built-in Kokoro voices are exposed. No voice cloning is used.
"""
from __future__ import annotations

import array
import hashlib
import importlib.util
import io
import logging
import math
import os
import re
import sys
import threading
import time
import wave
from collections import OrderedDict
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

import models as model_catalog

log = logging.getLogger("sidekick.tts")

MODEL_DIR_NAME = "kokoro"
MODEL_FILE = "kokoro-v1.0.onnx"
VOICES_FILE = "voices-v1.0.bin"
MODEL_URLS: Dict[str, str] = {
    MODEL_FILE: "https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.1/kokoro-v1.0.onnx",
    VOICES_FILE: "https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.1/voices-v1.0.bin",
}
# Minimum plausible sizes catch empty files, HTML error pages, and cut-off
# downloads before the model is loaded. The real files are about 310 MB and 27 MB.
MIN_FILE_BYTES: Dict[str, int] = {
    MODEL_FILE: 50 * 1024 * 1024,
    VOICES_FILE: 1 * 1024 * 1024,
}
MODEL_LABEL = "kokoro-v1.0"
MAX_TEXT_CHARS = 4000
CHUNK_MAX_CHARS = 240
CHUNK_PAUSE_SECONDS = 0.12
CACHE_MAX_ENTRIES = 64
DEFAULT_VOICE = "af_bella"
DOWNLOAD_RETRY_SECONDS = 10.0

# Exactly five built-in Kokoro voices. ``rate`` is the voice's normal speaking
# rate; bm_george is slowed to 0.9 for a calm, formal "Jarvis-style" tone.
SUPPORTED_VOICES: List[Dict[str, Any]] = [
    {
        "id": "af_bella",
        "label": "Bella",
        "description": "American female, warm",
        "language": "en-us",
        "rate": 1.0,
        "lang": "en-us",
    },
    {
        "id": "am_michael",
        "label": "Michael",
        "description": "American male, calm",
        "language": "en-us",
        "rate": 1.0,
        "lang": "en-us",
    },
    {
        "id": "bf_emma",
        "label": "Emma",
        "description": "British female",
        "language": "en-gb",
        "rate": 1.0,
        "lang": "en-gb",
    },
    {
        "id": "am_onyx",
        "label": "Onyx",
        "description": "American male, deep",
        "language": "en-us",
        "rate": 1.0,
        "lang": "en-us",
    },
    {
        "id": "bm_george",
        "label": "George (Jarvis-style)",
        "description": "British male, formal. Jarvis-style calm, formal tone at a slower rate.",
        "language": "en-gb",
        "rate": 0.9,
        "lang": "en-gb",
    },
]
VOICE_BY_ID: Dict[str, Dict[str, Any]] = {v["id"]: v for v in SUPPORTED_VOICES}
VOICE_IDS: List[str] = [v["id"] for v in SUPPORTED_VOICES]

_SENTENCE_SPLIT = re.compile(r"(?<=[.!?…])\s+")
_CLAUSE_SPLIT = re.compile(r"(?<=[,;:])\s+")


class TtsError(Exception):
    """A readable text-to-speech error with the HTTP status to return."""

    def __init__(self, message: str, status: int = 400) -> None:
        super().__init__(message)
        self.status = int(status)


@dataclass
class SpeechResult:
    wav: bytes
    chunks: int
    cache: str
    voice: str
    speed: float


def kokoro_installed() -> bool:
    """True when the optional kokoro-onnx package is importable."""
    try:
        return importlib.util.find_spec("kokoro_onnx") is not None
    except Exception:  # noqa: BLE001
        return False


def split_text_chunks(text: str, max_chars: int = CHUNK_MAX_CHARS) -> List[str]:
    """Split a reply into short chunks, keeping the original word order.

    Sentence boundaries are preferred, then clauses, then word boundaries. A
    single very long word is cut at ``max_chars``. Every returned chunk is
    non-empty and no longer than ``max_chars``.
    """
    if max_chars < 8:
        raise ValueError("max_chars must be at least 8")
    cleaned = " ".join(str(text or "").split())
    if not cleaned:
        return []
    if len(cleaned) <= max_chars:
        return [cleaned]

    chunks: List[str] = []
    current = ""
    for sentence in [s.strip() for s in _SENTENCE_SPLIT.split(cleaned) if s.strip()]:
        if len(sentence) > max_chars:
            if current:
                chunks.append(current)
                current = ""
            chunks.extend(_split_long_piece(sentence, max_chars))
            continue
        if not current:
            current = sentence
        elif len(current) + 1 + len(sentence) <= max_chars:
            current = current + " " + sentence
        else:
            chunks.append(current)
            current = sentence
    if current:
        chunks.append(current)
    return [c for c in chunks if c]


def _split_long_piece(piece: str, max_chars: int) -> List[str]:
    units = [u.strip() for u in _CLAUSE_SPLIT.split(piece) if u.strip()]
    out: List[str] = []
    current = ""
    for unit in units:
        if len(unit) <= max_chars:
            if not current:
                current = unit
            elif len(current) + 1 + len(unit) <= max_chars:
                current = current + " " + unit
            else:
                out.append(current)
                current = unit
            continue
        if current:
            out.append(current)
            current = ""
        out.extend(_split_by_words(unit, max_chars))
    if current:
        out.append(current)
    return out


def _split_by_words(text: str, max_chars: int) -> List[str]:
    out: List[str] = []
    current = ""
    for word in text.split(" "):
        word = word.strip()
        if not word:
            continue
        if len(word) > max_chars:
            if current:
                out.append(current)
                current = ""
            for i in range(0, len(word), max_chars):
                part = word[i : i + max_chars]
                if part:
                    out.append(part)
            continue
        if not current:
            current = word
        elif len(current) + 1 + len(word) <= max_chars:
            current = current + " " + word
        else:
            out.append(current)
            current = word
    if current:
        out.append(current)
    return out


def _pcm16_from_samples(samples: Any) -> bytes:
    """Convert float samples in [-1, 1] to 16-bit little-endian mono PCM."""
    try:
        import numpy as np  # type: ignore

        arr = np.asarray(samples, dtype=np.float32).reshape(-1)
        return (np.clip(arr, -1.0, 1.0) * 32767.0).astype("<i2").tobytes()
    except Exception:  # noqa: BLE001 - pure Python fallback (tests / no numpy)
        values = samples.tolist() if hasattr(samples, "tolist") else list(samples)
        pcm = array.array("h")
        for value in values:
            x = float(value)
            if x > 1.0:
                x = 1.0
            elif x < -1.0:
                x = -1.0
            pcm.append(int(x * 32767.0))
        if sys.byteorder != "little":
            pcm.byteswap()
        return pcm.tobytes()


def make_wav(pcm: bytes, sample_rate: int) -> bytes:
    """Wrap mono 16-bit PCM in a standard WAV container."""
    buf = io.BytesIO()
    with wave.open(buf, "wb") as writer:
        writer.setnchannels(1)
        writer.setsampwidth(2)
        writer.setframerate(int(sample_rate))
        writer.writeframes(pcm)
    return buf.getvalue()


def wav_pcm(wav_bytes: bytes) -> Tuple[bytes, int]:
    """Return (mono 16-bit PCM frames, sample rate) for a WAV."""
    try:
        with wave.open(io.BytesIO(wav_bytes), "rb") as reader:
            if reader.getnchannels() != 1 or reader.getsampwidth() != 2:
                raise ValueError("expected mono 16-bit audio")
            return reader.readframes(reader.getnframes()), int(reader.getframerate())
    except Exception as exc:  # noqa: BLE001
        raise TtsError("Kokoro returned audio in an unexpected format: {}".format(exc), 503)


class AudioCache:
    """Small bounded LRU cache of synthesized WAV clips (one per text chunk).

    Repeated short lines, such as \"Opening Spotify.\", reuse the stored audio
    instead of running Kokoro again. Keys include the voice and the speaking
    rate, so different voices never share cached audio.
    """

    def __init__(self, max_entries: int = CACHE_MAX_ENTRIES) -> None:
        self._lock = threading.Lock()
        self._data: "OrderedDict[str, bytes]" = OrderedDict()
        self._max = max(1, int(max_entries))
        self.hits = 0
        self.misses = 0

    @staticmethod
    def key(voice: str, speed: float, text: str) -> str:
        raw = "{}|{:.3f}|{}".format(voice, float(speed), text)
        return hashlib.sha256(raw.encode("utf-8")).hexdigest()

    def get(self, key: str) -> Optional[bytes]:
        with self._lock:
            value = self._data.get(key)
            if value is None:
                self.misses += 1
                return None
            self._data.move_to_end(key)
            self.hits += 1
            return value

    def put(self, key: str, value: bytes) -> None:
        with self._lock:
            self._data[key] = value
            self._data.move_to_end(key)
            while len(self._data) > self._max:
                self._data.popitem(last=False)

    def clear(self) -> None:
        with self._lock:
            self._data.clear()
            self.hits = 0
            self.misses = 0

    def stats(self) -> Dict[str, int]:
        with self._lock:
            return {
                "entries": len(self._data),
                "max_entries": self._max,
                "hits": self.hits,
                "misses": self.misses,
            }


class Tts:
    def __init__(self) -> None:
        self._lock = threading.RLock()
        self._load_lock = threading.Lock()
        self._synth_lock = threading.Lock()
        self._kokoro = None
        self._detected = False
        self.mode = "none"
        self.ready = False
        self.loading = False
        self.error: Optional[str] = None
        self.progress: Optional[float] = None
        self._download_thread: Optional[threading.Thread] = None
        self._last_download_failure = 0.0
        self.cache = AudioCache()

    # ------------------------------------------------------------------
    # Files and detection
    # ------------------------------------------------------------------

    def model_dir(self) -> Path:
        return model_catalog.models_dir() / MODEL_DIR_NAME

    def model_path(self) -> Path:
        return self.model_dir() / MODEL_FILE

    def voices_path(self) -> Path:
        return self.model_dir() / VOICES_FILE

    @staticmethod
    def _file_ok(path: Path, name: str) -> bool:
        try:
            return path.is_file() and path.stat().st_size >= MIN_FILE_BYTES.get(name, 1)
        except OSError:
            return False

    def _files_present(self) -> bool:
        root = self.model_dir()
        return all(self._file_ok(root / name, name) for name in (MODEL_FILE, VOICES_FILE))

    def detect(self) -> None:
        start_download = False
        with self._lock:
            self._detected = True
            self._kokoro = None
            if os.environ.get("SIDEKICK_MOCK") == "1":
                self.mode = "mock"
                self.ready = False
                self.loading = False
                self.progress = None
                self.error = "Text-to-speech is not available in mock mode."
                return
            if not kokoro_installed():
                self.mode = "none"
                self.ready = False
                self.loading = False
                self.progress = None
                self.error = (
                    "Kokoro text-to-speech is not installed. The optional packages install on the "
                    "next app launch (requirements-tts.txt); then press Check again."
                )
                return
            self.mode = "kokoro"
            if self._files_present():
                self.ready = True
                self.loading = False
                self.progress = None
                self.error = None
                return
            self.ready = False
            self.loading = True
            self.progress = 0.0
            self.error = "Downloading the Kokoro voice model (first run only)…"
            start_download = True
        if start_download:
            self._start_download()

    def _ensure(self) -> None:
        if not self._detected:
            self.detect()

    def _start_download(self) -> None:
        with self._lock:
            if self._download_thread is not None and self._download_thread.is_alive():
                return
            self.mode = "kokoro"
            self.loading = True
            self.ready = False
            self.progress = 0.0
            self.error = "Downloading the Kokoro voice model (first run only)…"
            thread = threading.Thread(
                target=self._download_models, name="sidekick-kokoro-download", daemon=True
            )
            self._download_thread = thread
        thread.start()

    def _download_models(self) -> None:
        try:
            root = self.model_dir()
            root.mkdir(parents=True, exist_ok=True)
            names = (MODEL_FILE, VOICES_FILE)
            for idx, name in enumerate(names):
                dest = root / name
                if self._file_ok(dest, name):
                    continue

                def progress(frac: float, _idx: int = idx) -> None:
                    part = max(0.0, min(1.0, float(frac)))
                    with self._lock:
                        self.progress = round((_idx + part) / len(names), 4)

                model_catalog.PullManager._download(MODEL_URLS[name], dest, progress)
            with self._lock:
                self.loading = False
                self.ready = True
                self.progress = None
                self.error = None
                self._download_thread = None
        except Exception as exc:  # noqa: BLE001 - report any failure in status
            log.warning("Kokoro model download failed: %s", exc)
            with self._lock:
                self.loading = False
                self.ready = False
                self.progress = None
                self._download_thread = None
                self._last_download_failure = time.time()
                self.error = (
                    "Could not download the Kokoro voice model: {}. Check your connection and "
                    "press Check again.".format(str(exc)[:160])
                )

    # ------------------------------------------------------------------
    # API
    # ------------------------------------------------------------------

    def status(self) -> Dict[str, Any]:
        self._ensure()
        retry = False
        with self._lock:
            if self.mode == "kokoro" and not self.loading and not self._files_present():
                now = time.time()
                if now - self._last_download_failure >= DOWNLOAD_RETRY_SECONDS:
                    retry = True
        if retry:
            self._start_download()
        with self._lock:
            ready = bool(
                self.mode == "kokoro"
                and self.ready
                and not self.loading
                and self._files_present()
            )
            loading = bool(self.loading)
            return {
                "ready": ready,
                "loading": loading,
                "mode": self.mode,
                "model": MODEL_LABEL if self.mode == "kokoro" else None,
                "voices": list(VOICE_IDS) if ready else [],
                "error": None if ready else self.error,
                "progress": self.progress if loading else None,
                "max_text_chars": MAX_TEXT_CHARS,
            }

    def voices_payload(self) -> Dict[str, Any]:
        return {
            "voices": [
                {
                    "id": v["id"],
                    "label": v["label"],
                    "description": v["description"],
                    "language": v["language"],
                    "rate": v["rate"],
                }
                for v in SUPPORTED_VOICES
            ],
            "default": DEFAULT_VOICE,
        }

    @staticmethod
    def _parse_speed(speed: Any) -> float:
        if speed is None:
            return 1.0
        if isinstance(speed, bool):
            raise TtsError("Speed must be a number between 0.5 and 2.0.", 400)
        try:
            value = float(speed)
        except (TypeError, ValueError):
            raise TtsError("Speed must be a number between 0.5 and 2.0.", 400)
        if not math.isfinite(value) or value < 0.5 or value > 2.0:
            raise TtsError("Speed must be a number between 0.5 and 2.0.", 400)
        return value

    def _get_kokoro(self):
        """Load the Kokoro ONNX model once. Fails softly with TtsError."""
        with self._load_lock:
            with self._lock:
                if self._kokoro is not None:
                    return self._kokoro
                if not self._files_present():
                    raise TtsError(
                        "The Kokoro voice model is not downloaded yet. It downloads on first run; "
                        "check Settings > Voice and try again.",
                        503,
                    )
                self.loading = True
                self.ready = False
                self.progress = None
                self.error = "Loading the Kokoro voice model…"
            try:
                from kokoro_onnx import Kokoro  # type: ignore
            except Exception as exc:  # noqa: BLE001
                message = "Kokoro text-to-speech is not installed: {}".format(str(exc)[:160])
                with self._lock:
                    self.mode = "none"
                    self.loading = False
                    self.ready = False
                    self.error = message
                raise TtsError(message, 503)
            try:
                kokoro = Kokoro(str(self.model_path()), str(self.voices_path()))
                if hasattr(kokoro, "get_voices"):
                    available = {str(v) for v in kokoro.get_voices()}
                    missing = [vid for vid in VOICE_IDS if vid not in available]
                    if missing:
                        raise RuntimeError(
                            "the voices file is missing: {}".format(", ".join(missing))
                        )
            except Exception as exc:  # noqa: BLE001
                message = "Could not load Kokoro text-to-speech: {}".format(str(exc)[:180])
                with self._lock:
                    self.loading = False
                    self.ready = False
                    self.error = message
                raise TtsError(message, 503)
            with self._lock:
                self._kokoro = kokoro
                self.loading = False
                self.ready = True
                self.error = None
                return kokoro

    def _synthesize_chunk(self, spec: Dict[str, Any], speed: float, text: str) -> bytes:
        kokoro = self._get_kokoro()
        try:
            with self._synth_lock:
                samples, sample_rate = kokoro.create(
                    text, voice=spec["id"], speed=float(speed), lang=spec["lang"]
                )
        except TtsError:
            raise
        except Exception as exc:  # noqa: BLE001
            message = "Kokoro could not make speech: {}".format(str(exc)[:160])
            log.warning("Kokoro synthesis failed: %s", exc)
            raise TtsError(message, 503)
        if samples is None or len(samples) == 0:
            raise TtsError("Kokoro returned no audio.", 503)
        return make_wav(_pcm16_from_samples(samples), int(sample_rate or 24000))

    def synthesize(
        self, text: Any, voice: Optional[str] = None, speed: Any = None
    ) -> SpeechResult:
        """Turn text into one WAV. Long text is chunked, cached, and joined in order."""
        self._ensure()
        if not isinstance(text, str):
            raise TtsError("Text must be a string.", 400)
        text = text.strip()
        if not text:
            raise TtsError("Text is empty.", 400)
        if len(text) > MAX_TEXT_CHARS:
            raise TtsError(
                "Text is too long for text-to-speech (max {} characters).".format(MAX_TEXT_CHARS),
                413,
            )
        voice_id = str(voice).strip() if isinstance(voice, str) and voice.strip() else DEFAULT_VOICE
        spec = VOICE_BY_ID.get(voice_id)
        if spec is None:
            raise TtsError(
                "Unknown voice '{}'. Choose one of: {}.".format(voice_id, ", ".join(VOICE_IDS)),
                400,
            )
        multiplier = self._parse_speed(speed)
        rate = round(float(spec["rate"]) * multiplier, 3)

        with self._lock:
            mode = self.mode
            loading = self.loading
            error = self.error
        if mode in ("mock", "none"):
            raise TtsError(error or "Text-to-speech is not ready.", 503)
        if mode == "kokoro":
            if not self._files_present():
                if not loading:
                    self._start_download()
                raise TtsError(
                    "The Kokoro voice model is loading (first-run download). Try again in a moment.",
                    503,
                )
            if loading and not self.ready:
                raise TtsError(
                    error or "The Kokoro voice model is loading. Try again in a moment.", 503
                )

        chunks = split_text_chunks(text)
        if not chunks:
            raise TtsError("Text is empty.", 400)

        clips: List[bytes] = []
        hits = 0
        misses = 0
        for chunk in chunks:
            key = AudioCache.key(spec["id"], rate, chunk)
            cached = self.cache.get(key)
            if cached is None:
                cached = self._synthesize_chunk(spec, rate, chunk)
                self.cache.put(key, cached)
                misses += 1
            else:
                hits += 1
            clips.append(cached)

        if len(clips) == 1:
            wav = clips[0]
        else:
            parts: List[bytes] = []
            sample_rate: Optional[int] = None
            for idx, clip in enumerate(clips):
                frames, clip_rate = wav_pcm(clip)
                if sample_rate is None:
                    sample_rate = clip_rate
                elif clip_rate != sample_rate:
                    raise TtsError("Text-to-speech chunks had different sample rates.", 503)
                if idx > 0 and sample_rate:
                    parts.append(b"\x00\x00" * int(sample_rate * CHUNK_PAUSE_SECONDS))
                parts.append(frames)
            wav = make_wav(b"".join(parts), sample_rate or 24000)

        cache_label = "hit" if misses == 0 else ("miss" if hits == 0 else "mixed")
        return SpeechResult(
            wav=wav, chunks=len(chunks), cache=cache_label, voice=voice_id, speed=rate
        )
