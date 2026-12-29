"""Speech-to-text unit tests (no real model or audio needed)."""
from __future__ import annotations

import pytest

import stt
from stt import Stt, SttError


def test_none_mode_raises_clear_error():
    s = Stt()
    s._detected = True
    s.mode = "none"
    s.error = "No speech-to-text backend."
    assert s.status()["ready"] is False
    with pytest.raises(SttError) as exc:
        s.transcribe(b"not-audio", "audio/webm", True)
    assert "No speech-to-text" in str(exc.value)


def test_local_model_dir_reads_downloaded_model(tmp_path, monkeypatch):
    monkeypatch.setenv("SIDEKICK_MODELS_DIR", str(tmp_path))
    s = Stt()
    assert s._local_model_dir() is None
    d = tmp_path / "whisper-small"
    d.mkdir()
    (d / "model.bin").write_bytes(b"x")
    (d / "config.json").write_text("{}")
    assert s._local_model_dir() == str(d)


def test_faster_whisper_without_model_is_not_ready(tmp_path, monkeypatch):
    monkeypatch.setenv("SIDEKICK_MODELS_DIR", str(tmp_path))
    s = Stt()
    s._detected = True
    s.mode = "faster-whisper"
    s.ready = True
    s._model_name = "small"
    st = s.status()
    assert st["ready"] is False
    assert "not downloaded" in (st["error"] or "")


def test_mock_mode_returns_empty():
    s = Stt()
    s._detected = True
    s.mode = "mock"
    assert s.transcribe(b"anything", "audio/webm", False) == ""


def test_suffix_for_common_browser_mime_types():
    assert stt._suffix_for_mime("audio/webm;codecs=opus") == ".webm"
    assert stt._suffix_for_mime("audio/mp4") == ".m4a"
    assert stt._suffix_for_mime("audio/wav") == ".wav"
