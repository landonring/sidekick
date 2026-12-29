"""Text-to-speech tests. No real Kokoro model or network is needed."""
from __future__ import annotations

import io
import wave

import pytest
from fastapi.testclient import TestClient

import server
import tts as tts_mod
from tts import AudioCache, Tts, TtsError, split_text_chunks

HEADERS = {"X-Sidekick-Token": "test-token"}


@pytest.fixture(scope="module")
def client():
    with TestClient(server.app, headers=HEADERS) as c:
        yield c


@pytest.fixture(autouse=True)
def restore_tts():
    rt = server.get_runtime()
    original = rt.tts
    yield
    rt.tts = original


class FakeKokoro:
    def __init__(self):
        self.calls = []

    def get_voices(self):
        return list(tts_mod.VOICE_IDS) + ["af_heart", "af_sarah"]

    def create(self, text, voice, speed, lang):
        self.calls.append({"text": text, "voice": voice, "speed": speed, "lang": lang})
        # A short, deterministic tone-like clip.
        return [0.0, 0.2, -0.2, 0.1, 0.0], 24000


def _write_model_files(tmp_path):
    root = tmp_path / "kokoro"
    root.mkdir(parents=True, exist_ok=True)
    # Sparse dummy files with plausible sizes; no real model data is needed.
    for name, size in (
        (tts_mod.MODEL_FILE, tts_mod.MIN_FILE_BYTES[tts_mod.MODEL_FILE]),
        (tts_mod.VOICES_FILE, tts_mod.MIN_FILE_BYTES[tts_mod.VOICES_FILE]),
    ):
        with open(root / name, "wb") as fh:
            fh.truncate(size)


def make_ready_tts(monkeypatch, tmp_path, client=None):
    """A Tts in real mode with dummy model files and a fake Kokoro engine."""
    monkeypatch.setenv("SIDEKICK_MODELS_DIR", str(tmp_path))
    monkeypatch.delenv("SIDEKICK_MOCK", raising=False)
    monkeypatch.setattr(tts_mod, "kokoro_installed", lambda: True)
    _write_model_files(tmp_path)
    t = Tts()
    fake = FakeKokoro()
    t._get_kokoro = lambda: fake  # type: ignore[method-assign]
    t.detect()
    if client is not None:
        server.get_runtime().tts = t
    return t, fake


# --- voices ---------------------------------------------------------------


def test_voice_list_is_exactly_five():
    payload = Tts().voices_payload()
    assert payload["default"] == "af_bella"
    voices = payload["voices"]
    assert [v["id"] for v in voices] == [
        "af_bella",
        "am_michael",
        "bf_emma",
        "am_onyx",
        "bm_george",
    ]
    by_id = {v["id"]: v for v in voices}
    for v in voices:
        assert set(v.keys()) == {"id", "label", "description", "language", "rate"}
        assert v["label"] and v["description"]
    assert "warm" in by_id["af_bella"]["description"].lower()
    assert "calm" in by_id["am_michael"]["description"].lower()
    assert "british female" in by_id["bf_emma"]["description"].lower()
    assert "deep" in by_id["am_onyx"]["description"].lower()
    assert "jarvis-style" in by_id["bm_george"]["label"].lower()
    assert "formal" in by_id["bm_george"]["description"].lower()
    assert by_id["bm_george"]["rate"] == 0.9
    assert by_id["af_bella"]["rate"] == 1.0


# --- chunking helpers -----------------------------------------------------


def test_split_text_chunks_short_text_is_one_chunk():
    assert split_text_chunks("Hello there.") == ["Hello there."]
    assert split_text_chunks("   ") == []
    assert split_text_chunks("One. Two.", max_chars=50) == ["One. Two."]


def test_split_text_chunks_long_text_keeps_order_and_limit():
    sentences = [
        "First sentence is here.",
        "Second sentence adds a little more detail.",
        "Third sentence talks about the weather today.",
        "Fourth sentence finishes the reply for you.",
    ]
    text = " ".join(sentences)
    chunks = split_text_chunks(text, max_chars=55)
    assert len(chunks) >= 3
    assert all(0 < len(c) <= 55 for c in chunks)
    assert [w for c in chunks for w in c.split()] == text.split()
    assert chunks[0].startswith("First sentence")


def test_split_text_chunks_long_word_and_clauses():
    chunks = split_text_chunks("alpha, beta, gamma, delta, epsilon", max_chars=14)
    assert all(0 < len(c) <= 14 for c in chunks)
    assert [w.strip(",") for c in chunks for w in c.split()] == [
        "alpha",
        "beta",
        "gamma",
        "delta",
        "epsilon",
    ]
    word = "x" * 30
    parts = split_text_chunks(word, max_chars=12)
    assert parts == ["x" * 12, "x" * 12, "x" * 6]


def test_split_text_chunks_rejects_tiny_limit():
    with pytest.raises(ValueError):
        split_text_chunks("hello", max_chars=4)


# --- caching helpers ------------------------------------------------------


def test_audio_cache_lru_and_key_includes_voice_and_speed():
    cache = AudioCache(max_entries=2)
    k1 = AudioCache.key("af_bella", 1.0, "Hello.")
    k2 = AudioCache.key("af_bella", 1.0, "Bye.")
    k3 = AudioCache.key("bm_george", 0.9, "Hello.")
    assert len({k1, k2, k3}) == 3

    assert cache.get(k1) is None
    cache.put(k1, b"one")
    cache.put(k2, b"two")
    assert cache.get(k1) == b"one"  # k1 becomes most recently used
    cache.put(k3, b"three")
    assert cache.get(k2) is None  # k2 was evicted
    assert cache.get(k1) == b"one"
    assert cache.get(k3) == b"three"
    stats = cache.stats()
    assert stats["entries"] == 2 and stats["max_entries"] == 2
    assert stats["hits"] >= 2 and stats["misses"] >= 2


# --- model state ----------------------------------------------------------


def test_status_missing_install_is_clear(monkeypatch, tmp_path):
    monkeypatch.setenv("SIDEKICK_MODELS_DIR", str(tmp_path))
    monkeypatch.delenv("SIDEKICK_MOCK", raising=False)
    monkeypatch.setattr(tts_mod, "kokoro_installed", lambda: False)
    t = Tts()
    t.detect()
    st = t.status()
    assert st["ready"] is False
    assert st["loading"] is False
    assert st["mode"] == "none"
    assert st["voices"] == []
    assert "not installed" in (st["error"] or "").lower()
    with pytest.raises(TtsError) as exc:
        t.synthesize("Hello", "af_bella")
    assert exc.value.status == 503
    assert "not installed" in str(exc.value).lower()


def test_status_loading_and_download_only_when_files_missing(monkeypatch, tmp_path):
    monkeypatch.setenv("SIDEKICK_MODELS_DIR", str(tmp_path))
    monkeypatch.delenv("SIDEKICK_MOCK", raising=False)
    monkeypatch.setattr(tts_mod, "kokoro_installed", lambda: True)
    started = []
    t = Tts()
    t._start_download = lambda: started.append("start")  # type: ignore[method-assign]
    t.detect()
    assert started == ["start"]
    st = t.status()
    assert st["ready"] is False
    assert st["loading"] is True
    assert st["mode"] == "kokoro"
    assert st["voices"] == []
    assert "download" in (st["error"] or "").lower()
    assert st["progress"] == 0.0
    assert st["max_text_chars"] == tts_mod.MAX_TEXT_CHARS

    # Loading blocks /tts with a clear 503 error.
    with pytest.raises(TtsError) as exc:
        t.synthesize("Hello", "af_bella")
    assert exc.value.status == 503
    assert "loading" in str(exc.value).lower()


def test_status_ready_when_files_exist_and_detect_does_not_download(monkeypatch, tmp_path):
    monkeypatch.setenv("SIDEKICK_MODELS_DIR", str(tmp_path))
    monkeypatch.delenv("SIDEKICK_MOCK", raising=False)
    monkeypatch.setattr(tts_mod, "kokoro_installed", lambda: True)
    _write_model_files(tmp_path)
    started = []
    t = Tts()
    t._start_download = lambda: started.append("start")  # type: ignore[method-assign]
    t.detect()
    assert started == []
    st = t.status()
    assert st["ready"] is True
    assert st["loading"] is False
    assert st["error"] is None
    assert st["voices"] == tts_mod.VOICE_IDS
    assert st["model"] == "kokoro-v1.0"


def test_mock_mode_status():
    t = Tts()
    t.detect()
    st = t.status()
    assert st["ready"] is False
    assert st["mode"] == "mock"
    assert "mock" in (st["error"] or "").lower()


def test_status_download_failure_reports_clear_error(monkeypatch, tmp_path):
    monkeypatch.setenv("SIDEKICK_MODELS_DIR", str(tmp_path))
    monkeypatch.delenv("SIDEKICK_MOCK", raising=False)
    monkeypatch.setattr(tts_mod, "kokoro_installed", lambda: True)
    def fail_download(url, dest, cb):
        raise RuntimeError("offline")

    monkeypatch.setattr(
        tts_mod.model_catalog.PullManager, "_download", staticmethod(fail_download)
    )
    t = Tts()
    t._detected = True
    t.mode = "kokoro"
    t.loading = False
    t._download_models()  # catches the failure and stores a readable error
    st = t.status()
    assert st["ready"] is False
    assert st["loading"] is False
    assert "could not download" in (st["error"] or "").lower()


# --- synthesis, chunk order, caching -------------------------------------


def test_synthesize_chunks_in_order_and_caches(monkeypatch, tmp_path):
    t, fake = make_ready_tts(monkeypatch, tmp_path)
    long_text = (
        "First sentence is here and says hello to you today. "
        "Second sentence adds a little more detail for you about the task. "
        "Third sentence talks about the weather and the time for tomorrow. "
        "Fourth sentence finishes the reply in a calm, clear voice for you."
    )
    expected_chunks = split_text_chunks(long_text)
    assert len(expected_chunks) >= 2

    first = t.synthesize(long_text, "af_bella")
    assert first.chunks == len(expected_chunks)
    assert first.cache == "miss"
    assert first.voice == "af_bella" and first.speed == 1.0
    assert first.wav.startswith(b"RIFF") and first.wav[8:12] == b"WAVE"
    assert [c["text"] for c in fake.calls] == expected_chunks
    assert all(c["voice"] == "af_bella" and c["speed"] == 1.0 for c in fake.calls)
    with wave.open(io.BytesIO(first.wav), "rb") as r:
        assert r.getnchannels() == 1 and r.getsampwidth() == 2 and r.getframerate() == 24000
        frames = r.getnframes()
    # All fake chunks have 5 frames each, plus a short pause between chunks.
    assert frames == 5 * len(expected_chunks) + 2880 * (len(expected_chunks) - 1)

    # Same text, same voice: every chunk comes from the cache.
    second = t.synthesize(long_text, "af_bella")
    assert second.cache == "hit"
    assert second.wav == first.wav
    assert len(fake.calls) == len(expected_chunks)

    # A short repeated line is cached too.
    one = t.synthesize("Opening Spotify.", "af_bella")
    two = t.synthesize("Opening Spotify.", "af_bella")
    assert one.cache == "miss" and two.cache == "hit" and one.wav == two.wav
    assert len(fake.calls) == len(expected_chunks) + 1

    # Another voice does not reuse the cache.
    other = t.synthesize("Opening Spotify.", "am_michael")
    assert other.cache == "miss"
    assert fake.calls[-1]["voice"] == "am_michael"


def test_bm_george_is_slower_and_speed_multiplies(monkeypatch, tmp_path):
    t, fake = make_ready_tts(monkeypatch, tmp_path)
    george = t.synthesize("Good evening.", "bm_george")
    assert george.speed == 0.9
    assert fake.calls[-1]["voice"] == "bm_george" and fake.calls[-1]["speed"] == 0.9
    assert fake.calls[-1]["lang"] == "en-gb"

    faster = t.synthesize("Good evening.", "bm_george", 1.5)
    assert faster.speed == 1.35
    assert fake.calls[-1]["speed"] == 1.35

    bella = t.synthesize("Hello.", "af_bella", 1.1)
    assert bella.speed == 1.1


def test_synthesize_validation_errors(monkeypatch, tmp_path):
    t, fake = make_ready_tts(monkeypatch, tmp_path)
    cases = [
        ("", "af_bella", None, 400, "empty"),
        ("x" * (tts_mod.MAX_TEXT_CHARS + 1), "af_bella", None, 413, "too long"),
        ("Hello", "af_heart", None, 400, "unknown voice"),
        ("Hello", "af_bella", 2.5, 400, "speed"),
        ("Hello", "af_bella", 0.4, 400, "speed"),
        ("Hello", "af_bella", "fast", 400, "speed"),
    ]
    for text, voice, speed, status, needle in cases:
        with pytest.raises(TtsError) as exc:
            t.synthesize(text, voice, speed)
        assert exc.value.status == status, (text[:20], voice, speed, exc.value)
        assert needle in str(exc.value).lower(), str(exc.value)
    assert fake.calls == []


def test_kokoro_load_failure_is_soft(monkeypatch, tmp_path):
    monkeypatch.setenv("SIDEKICK_MODELS_DIR", str(tmp_path))
    monkeypatch.delenv("SIDEKICK_MOCK", raising=False)
    monkeypatch.setattr(tts_mod, "kokoro_installed", lambda: True)
    _write_model_files(tmp_path)
    t = Tts()
    t.detect()

    class BrokenKokoro:
        def __init__(self, *args, **kwargs):
            raise RuntimeError("bad onnx file")

    import sys
    import types

    monkeypatch.setitem(sys.modules, "kokoro_onnx", types.SimpleNamespace(Kokoro=BrokenKokoro))
    with pytest.raises(TtsError) as exc:
        t.synthesize("Hello", "af_bella")
    assert exc.value.status == 503
    assert "Could not load Kokoro" in str(exc.value)
    st = t.status()
    assert st["ready"] is False
    assert "Could not load Kokoro" in (st["error"] or "")


# --- endpoints ------------------------------------------------------------


def test_tts_auth_required():
    with TestClient(server.app) as c:
        assert c.get("/tts/status").status_code == 401
        assert c.get("/tts/voices").status_code == 401
        assert c.post("/tts", json={"text": "hi"}).status_code == 401


def test_tts_voices_endpoint(client):
    r = client.get("/tts/voices")
    assert r.status_code == 200
    data = r.json()
    assert len(data["voices"]) == 5
    assert data["default"] == "af_bella"
    assert "Jarvis-style" in data["voices"][4]["label"]
    assert all("label" in v and "description" in v for v in data["voices"])


def test_tts_status_endpoint_ready(client, monkeypatch, tmp_path):
    make_ready_tts(monkeypatch, tmp_path, client=client)
    r = client.get("/tts/status")
    assert r.status_code == 200
    data = r.json()
    assert set(data.keys()) == {
        "ready",
        "loading",
        "mode",
        "model",
        "voices",
        "error",
        "progress",
        "max_text_chars",
    }
    assert data["ready"] is True and data["loading"] is False and data["error"] is None
    assert data["voices"] == tts_mod.VOICE_IDS


def test_tts_status_endpoint_missing_install(client, monkeypatch, tmp_path):
    monkeypatch.setenv("SIDEKICK_MODELS_DIR", str(tmp_path))
    monkeypatch.delenv("SIDEKICK_MOCK", raising=False)
    monkeypatch.setattr(tts_mod, "kokoro_installed", lambda: False)
    t = Tts()
    t.detect()
    server.get_runtime().tts = t
    data = client.get("/tts/status").json()
    assert data["ready"] is False
    assert "not installed" in (data["error"] or "").lower()


def test_tts_endpoint_success_and_cache_headers(client, monkeypatch, tmp_path):
    t, fake = make_ready_tts(monkeypatch, tmp_path, client=client)
    r = client.post("/tts", json={"text": "Good evening.", "voice": "bm_george"})
    assert r.status_code == 200
    assert r.headers["content-type"].startswith("audio/wav")
    assert r.headers["x-sidekick-chunks"] == "1"
    assert r.headers["x-sidekick-cache"] == "miss"
    assert r.headers["x-sidekick-voice"] == "bm_george"
    assert r.headers["x-sidekick-speed"] == "0.900"
    assert r.content.startswith(b"RIFF")
    with wave.open(io.BytesIO(r.content), "rb") as w:
        assert w.getnframes() > 0

    again = client.post("/tts", json={"text": "Good evening.", "voice": "bm_george"})
    assert again.status_code == 200
    assert again.headers["x-sidekick-cache"] == "hit"
    assert again.content == r.content
    assert len(fake.calls) == 1

    long_text = (
        "One sentence here is long enough to need chunking. "
        "Two sentence here adds another detail for the reply. "
        "Three sentence here talks about the next step on screen. "
        "Four sentence here finishes the whole reply for you. "
        "Five sentence here adds one last detail to be sure. "
        "Six sentence here closes the reply in a calm voice."
    )
    long_resp = client.post("/tts", json={"text": long_text, "voice": "af_bella"})
    assert long_resp.status_code == 200
    assert int(long_resp.headers["x-sidekick-chunks"]) >= 2
    assert long_resp.headers["x-sidekick-cache"] == "miss"
    assert len(fake.calls) >= 2


def test_tts_endpoint_errors(client, monkeypatch, tmp_path):
    make_ready_tts(monkeypatch, tmp_path, client=client)
    too_long = client.post("/tts", json={"text": "x" * (tts_mod.MAX_TEXT_CHARS + 1)})
    assert too_long.status_code == 413
    assert "too long" in too_long.json()["detail"].lower()

    unknown = client.post("/tts", json={"text": "Hello", "voice": "af_heart"})
    assert unknown.status_code == 400
    assert "unknown voice" in unknown.json()["detail"].lower()

    empty = client.post("/tts", json={"text": "   "})
    assert empty.status_code == 400
    assert "empty" in empty.json()["detail"].lower()

    speed = client.post("/tts", json={"text": "Hello", "voice": "af_bella", "speed": 9})
    assert speed.status_code == 400
    assert "speed" in speed.json()["detail"].lower()


def test_tts_endpoint_missing_install_and_loading(client, monkeypatch, tmp_path):
    monkeypatch.setenv("SIDEKICK_MODELS_DIR", str(tmp_path))
    monkeypatch.delenv("SIDEKICK_MOCK", raising=False)
    monkeypatch.setattr(tts_mod, "kokoro_installed", lambda: False)
    t = Tts()
    t.detect()
    server.get_runtime().tts = t
    r = client.post("/tts", json={"text": "Hello", "voice": "af_bella"})
    assert r.status_code == 503
    assert "not installed" in r.json()["detail"].lower()

    loading = Tts()
    loading._detected = True
    loading.mode = "kokoro"
    loading.ready = False
    loading.loading = True
    loading.error = "Downloading the Kokoro voice model (first run only)…"
    server.get_runtime().tts = loading
    r2 = client.post("/tts", json={"text": "Hello", "voice": "af_bella"})
    assert r2.status_code == 503
    assert "loading" in r2.json()["detail"].lower()
    st = client.get("/tts/status").json()
    assert st["loading"] is True and st["ready"] is False
