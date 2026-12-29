"""Speech-to-text: local Whisper (faster-whisper / mlx-whisper), optional remote endpoint, mock."""
from __future__ import annotations

import importlib.util
import os
import platform
import tempfile
import threading
from typing import Any, Dict, Optional

import httpx

import models as model_catalog


class SttError(Exception):
    pass


def _suffix_for_mime(mime: str) -> str:
    mime = (mime or "").lower()
    if "wav" in mime:
        return ".wav"
    if "ogg" in mime:
        return ".ogg"
    if "mp4" in mime or "m4a" in mime or "aac" in mime:
        return ".m4a"
    if "mpeg" in mime or "mp3" in mime:
        return ".mp3"
    return ".webm"


class Stt:
    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._transcribe_lock = threading.Lock()
        self._model = None
        self._model_name: Optional[str] = None
        self._detected = False
        self.mode = "none"
        self.ready = False
        self.error: Optional[str] = None

    def detect(self) -> None:
        with self._lock:
            self._detected = True
            self._model = None
            self._model_name = None
            if os.environ.get("SIDEKICK_MOCK") == "1":
                self.mode = "mock"
                self.ready = False
                self.error = "Speech-to-text is not available in mock mode."
                return
            model_name = os.environ.get("SIDEKICK_WHISPER_MODEL", "small").strip() or "small"
            if importlib.util.find_spec("faster_whisper") is not None:
                self.mode = "faster-whisper"
                self.ready = True
                self.error = None
                self._model_name = model_name
                return
            if (
                platform.system() == "Darwin"
                and platform.machine() == "arm64"
                and importlib.util.find_spec("mlx_whisper") is not None
            ):
                self.mode = "mlx-whisper"
                self.ready = True
                self.error = None
                self._model_name = model_name
                return
            if os.environ.get("SIDEKICK_WHISPER_URL", "").strip():
                self.mode = "remote"
                self.ready = True
                self.error = None
                self._model_name = os.environ.get("SIDEKICK_WHISPER_MODEL", "whisper-1")
                return
            self.mode = "none"
            self.ready = False
            self._model_name = None
            self.error = (
                "No speech-to-text backend. Install faster-whisper (requirements-optional.txt) "
                "or set SIDEKICK_WHISPER_URL to an OpenAI-compatible transcription server."
            )

    def _ensure(self) -> None:
        if not self._detected:
            self.detect()

    def status(self) -> Dict[str, Any]:
        self._ensure()
        ready = bool(self.ready)
        error = self.error
        if self.mode == "faster-whisper" and not self._local_model_dir():
            ready = False
            error = (
                "The Whisper voice model is not downloaded. Open Settings, then Models, and download Whisper Small."
            )
        return {"ready": ready, "model": self._model_name, "error": error}

    def _local_model_dir(self) -> Optional[str]:
        """Path of the whisper model downloaded by Sidekick, if present."""
        try:
            folder = model_catalog.model_dir("whisper-small")
        except Exception:  # noqa: BLE001
            return None
        if (folder / "model.bin").is_file() and (folder / "config.json").is_file():
            return str(folder)
        return None

    def _get_faster_whisper(self):
        with self._lock:
            if self._model is None:
                try:
                    from faster_whisper import WhisperModel  # type: ignore
                except Exception as exc:  # noqa: BLE001
                    raise SttError("faster-whisper is not installed: {}".format(exc))
                local = self._local_model_dir()
                if not local:
                    raise SttError(
                        "The Whisper voice model is not downloaded. Open Settings, then Models, and download Whisper Small."
                    )
                try:
                    self._model = WhisperModel(
                        local,
                        device="cpu",
                        compute_type="int8",
                        cpu_threads=max(2, min(8, (os.cpu_count() or 4))),
                        local_files_only=True,
                    )
                except Exception as exc:  # noqa: BLE001
                    raise SttError("Could not load the Whisper model: {}".format(exc))
            return self._model

    def transcribe(self, audio: bytes, mime: str = "audio/webm", final: bool = True) -> str:
        self._ensure()
        if not audio:
            return ""
        if self.mode == "mock":
            return ""
        if self.mode == "none":
            raise SttError(self.error or "Speech-to-text is not ready.")
        suffix = _suffix_for_mime(mime)
        path = None
        try:
            with tempfile.NamedTemporaryFile(suffix=suffix, delete=False) as fh:
                fh.write(audio)
                path = fh.name

            if self.mode == "faster-whisper":
                model = self._get_faster_whisper()
                with self._transcribe_lock:
                    segments, _info = model.transcribe(
                        path,
                        vad_filter=True,
                        beam_size=1,
                        condition_on_previous_text=False,
                    )
                    return " ".join(str(seg.text).strip() for seg in segments).strip()

            if self.mode == "mlx-whisper":
                try:
                    import mlx_whisper  # type: ignore
                except Exception as exc:  # noqa: BLE001
                    raise SttError("mlx-whisper is not installed: {}".format(exc))
                repo = os.environ.get(
                    "SIDEKICK_MLX_WHISPER_REPO", "mlx-community/whisper-small-mlx"
                )
                result = mlx_whisper.transcribe(path, path_or_hf_repo=repo)
                return str(result.get("text") or "").strip()

            if self.mode == "remote":
                url = os.environ.get("SIDEKICK_WHISPER_URL", "").strip()
                if not url.endswith("/audio/transcriptions"):
                    url = url.rstrip("/") + "/audio/transcriptions"
                headers = {}
                key = os.environ.get("SIDEKICK_WHISPER_API_KEY", "").strip()
                if key:
                    headers["Authorization"] = "Bearer " + key
                with open(path, "rb") as fh:
                    files = {"file": ("audio" + suffix, fh.read(), mime or "audio/webm")}
                data = {"model": self._model_name or "whisper-1"}
                resp = httpx.post(url, headers=headers, files=files, data=data, timeout=90.0)
                if resp.status_code >= 400:
                    raise SttError("Transcription server returned HTTP {}".format(resp.status_code))
                return str(resp.json().get("text") or "").strip()

            return ""
        finally:
            if path:
                try:
                    os.unlink(path)
                except OSError:
                    pass
