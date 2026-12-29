"""Tests for cloud providers, key fallback notes, live tests, and /cloud API."""
import base64
import json
import os

import pytest
from fastapi.testclient import TestClient

import cloud
import server
from backends import Engine

HEADERS = {"X-Sidekick-Token": "test-token"}


def _client():
    return TestClient(server.app, headers=HEADERS)


def _ok_answer(color="red"):
    return json.dumps(
        {
            "choices": [
                {"message": {"role": "assistant", "content": "The color is " + color + "."}}
            ]
        }
    )


def _action_json(action="click"):
    return json.dumps(
        {
            "choices": [
                {
                    "message": {
                        "role": "assistant",
                        "content": json.dumps({"action": action, "x": 500, "y": 500, "say": "Click Save"}),
                    }
                }
            ]
        }
    )


class FakePost:
    """Fake provider HTTP endpoint: returns queued (status, body) or raises."""

    def __init__(self, responses):
        self.responses = list(responses)
        self.calls = []

    def __call__(self, url, headers, body, timeout=120.0):
        self.calls.append({"url": url, "headers": dict(headers), "body": body})
        item = self.responses.pop(0) if self.responses else (200, _action_json())
        if isinstance(item, Exception):
            raise item
        return item


GEMINI = cloud.get_provider("gemini")


def _keys(n=2):
    return [{"id": "id%d" % i, "name": "k%d" % i, "key": "secret-key-%d" % i} for i in range(1, n + 1)]


# --- catalog -----------------------------------------------------------------

def test_provider_catalog_shape_and_facts():
    payload = cloud.providers_payload()
    providers = payload["providers"]
    ids = [p["id"] for p in providers]
    assert ids == ["gemini", "groq", "openai", "openrouter", "custom"]
    for p in providers:
        for field in (
            "id", "label", "short", "key_url", "docs_url", "base_url", "models",
            "model_editable", "model_placeholder", "vision", "screen_control",
            "free_tier", "data_warning", "quota_scope", "quota_note", "custom",
        ):
            assert field in p, (p["id"], field)
        assert p["key_url"].startswith("https://") or p["id"] == "custom"
        if p["id"] != "custom":
            assert p["base_url"].startswith("https://")
        assert p["base_url"] != "" or p["id"] == "custom"
        assert isinstance(p["models"], list)
        assert p["vision"]["images"] in (True, False, None)
    by_id = {p["id"]: p for p in providers}
    # Gemini facts and exact warnings
    g = by_id["gemini"]
    assert g["vision"]["images"] is True
    assert g["free_tier"]["available"] is True
    assert g["data_warning"] == (
        "Warning: on the free tier, Google may use your prompts and screen images to improve "
        "its products. That matters because the images are your screen."
    )
    assert g["quota_note"] == (
        "Gemini free limits are counted per Google project. Two keys from the same project "
        "share one limit, so backups will not add quota. To get more free use, each key needs "
        "its own project in Google AI Studio."
    )
    assert g["models"][0]["id"] == "gemini-3.8-flash" and g["models"][0]["recommended"]
    # Groq vision model
    assert by_id["groq"]["models"][0]["id"] == "qwen/qwen3.8-27b"
    assert by_id["groq"]["free_tier"]["available"] is True
    # OpenRouter has free image models
    assert all(m["id"].endswith(":free") for m in by_id["openrouter"]["models"])
    assert any("nemotron-3.5-super-vl" in m["id"] for m in by_id["openrouter"]["models"])
    # OpenAI: no free API tier, models fetched live, images need a live test
    assert by_id["openai"]["free_tier"]["available"] is False
    assert by_id["openai"]["models"] == []
    assert "ChatGPT" in by_id["openai"]["free_tier"]["note"]
    assert by_id["custom"]["custom"] is True


def test_default_model_and_base_url_rules():
    assert cloud.default_model(GEMINI) == "gemini-3.8-flash"
    # Known providers ignore a caller base_url so keys go only to the provider.
    assert cloud.resolve_base_url(GEMINI, "https://evil.example") == GEMINI["base_url"]
    custom = cloud.get_provider("custom")
    assert cloud.resolve_base_url(custom, "https://api.example.com/v1/") == "https://api.example.com/v1"
    with pytest.raises(cloud.CloudConfigError):
        cloud.resolve_base_url(custom, "http://example.com/v1")
    with pytest.raises(cloud.CloudConfigError):
        cloud.resolve_base_url(custom, "")
    assert cloud.resolve_base_url(custom, "http://127.0.0.1:8080/v1").startswith("http://127.0.0.1")


# --- multi-key fallback ------------------------------------------------------

def test_fallback_rate_limit_note():
    fake = FakePost([(429, '{"error":{"message":"Too many requests"}}'), (200, _action_json())])
    b = cloud.CloudMultiBackend(GEMINI, "gemini-3.8-flash", _keys(2), post=fake)
    out = b.chat("vision", [{"role": "user", "content": "hi"}], max_tokens=600)
    assert "click" in out
    assert b.take_note() == "Gemini key 1 hit its limit, using key 2."
    assert b.take_note() is None
    assert len(fake.calls) == 2
    # Keys were sent in order, only to Gemini's own address.
    assert fake.calls[0]["headers"]["Authorization"] == "Bearer secret-key-1"
    assert fake.calls[1]["headers"]["Authorization"] == "Bearer secret-key-2"
    assert fake.calls[0]["url"] == GEMINI["base_url"] + "/chat/completions"
    # No secret leaks into the note.
    assert "secret-key" not in str(b.take_note())


def test_fallback_invalid_key_note():
    fake = FakePost([(401, '{"error":{"message":"invalid api key"}}'), (200, _action_json())])
    b = cloud.CloudMultiBackend(GEMINI, "gemini-3.8-flash", _keys(2), post=fake)
    b.chat("vision", [{"role": "user", "content": "hi"}])
    assert b.take_note() == "Gemini key 1 failed: invalid key, using key 2."


def test_fallback_two_failures_then_success():
    fake = FakePost(
        [
            (429, '{"error":{"message":"quota exceeded"}}'),
            (500, '{"error":{"message":"server exploded"}}'),
            (200, _action_json()),
        ]
    )
    b = cloud.CloudMultiBackend(GEMINI, "gemini-3.8-flash", _keys(3), post=fake)
    b.chat("vision", [{"role": "user", "content": "hi"}])
    note = b.take_note()
    assert "Gemini key 1 hit its limit." in note
    assert "Gemini key 2 failed: server error." in note
    assert "Using key 3." in note
    assert "secret-key" not in note


def test_fallback_network_error():
    fake = FakePost([TimeoutError("timed out"), (200, _action_json())])
    b = cloud.CloudMultiBackend(GEMINI, "gemini-3.8-flash", _keys(2), post=fake)
    b.chat("vision", [{"role": "user", "content": "hi"}])
    assert b.take_note() == "Gemini key 1 failed: no answer, using key 2."


def test_all_keys_fail_note_and_error():
    fake = FakePost([(429, "slow down"), (429, "slow down")])
    b = cloud.CloudMultiBackend(GEMINI, "gemini-3.8-flash", _keys(2), post=fake)
    with pytest.raises(RuntimeError) as exc:
        b.chat("vision", [{"role": "user", "content": "hi"}])
    assert "All 2 Gemini keys failed" in str(exc.value)
    note = b.take_note()
    assert note.startswith("All 2 Gemini keys failed.")
    assert "Gemini key 1 hit its limit." in note
    assert "secret-key" not in note


def test_invalid_key_in_400_body_retries_next_key():
    body = (
        '{"error":{"code":400,"message":"API key not valid. Please pass a valid API key.",'
        '"status":"INVALID_ARGUMENT","details":[{"reason":"API_KEY_INVALID"}]}}'
    )
    fake = FakePost([(400, body), (200, _action_json())])
    b = cloud.CloudMultiBackend(GEMINI, "gemini-3.8-flash", _keys(2), post=fake)
    b.chat("vision", [{"role": "user", "content": "hi"}])
    assert len(fake.calls) == 2
    assert b.take_note() == "Gemini key 1 failed: invalid key, using key 2."
    assert cloud.classify_status(400, body) == "auth"
    assert cloud.classify_status(400, '{"error":{"message":"Invalid image format"}}') == "bad_request"


def test_notes_use_visible_key_labels():
    keys = [
        {"id": "a", "name": "work", "key": "secret-a", "label": "key 2"},
        {"id": "b", "name": "home", "key": "secret-b", "label": "key 3"},
    ]
    fake = FakePost([(429, "limit"), (200, _action_json())])
    b = cloud.CloudMultiBackend(GEMINI, "gemini-3.8-flash", keys, post=fake)
    b.chat("vision", [{"role": "user", "content": "hi"}])
    assert b.take_note() == "Gemini key 2 hit its limit, using key 3."
    assert "secret" not in (b.take_note() or "")


def test_bad_request_note_has_no_double_period():
    fake = FakePost([(400, '{"error":{"message":"Invalid image format."}}')])
    b = cloud.CloudMultiBackend(GEMINI, "gemini-3.8-flash", _keys(2), post=fake)
    with pytest.raises(cloud.CloudRequestError):
        b.chat("vision", [{"role": "user", "content": "hi"}])
    note = b.take_note() or ""
    assert note.startswith("Gemini key 1 failed:")
    assert not note.endswith("..")


def test_bad_request_does_not_retry_other_keys():
    fake = FakePost([(400, '{"error":{"message":"model not found or bad image"}}')])
    b = cloud.CloudMultiBackend(GEMINI, "gemini-3.8-flash", _keys(2), post=fake)
    with pytest.raises(cloud.CloudRequestError):
        b.chat("vision", [{"role": "user", "content": "hi"}])
    assert len(fake.calls) == 1
    assert "failed:" in (b.take_note() or "")
    assert "key 2" not in (b.take_note() or "")


def test_quota_in_400_body_counts_as_limit():
    fake = FakePost([(400, '{"error":{"message":"You exceeded your current quota"}}'), (200, _action_json())])
    b = cloud.CloudMultiBackend(GEMINI, "gemini-3.8-flash", _keys(2), post=fake)
    b.chat("vision", [{"role": "user", "content": "hi"}])
    assert b.take_note() == "Gemini key 1 hit its limit, using key 2."


def test_request_shapes_per_provider():
    groq = cloud.get_provider("groq")
    fake = FakePost([(200, _action_json())])
    b = cloud.CloudMultiBackend(groq, "qwen/qwen3.8-27b", _keys(1), post=fake)
    b.chat("vision", [{"role": "user", "content": "hi"}], max_tokens=600, temperature=0.0)
    body = fake.calls[0]["body"]
    assert body["model"] == "qwen/qwen3.8-27b"
    assert body["max_tokens"] == 600 and body["temperature"] == 0.0
    assert "max_completion_tokens" not in body
    assert fake.calls[0]["url"] == "https://api.groq.com/openai/v1/chat/completions"

    openai_p = cloud.get_provider("openai")
    fake2 = FakePost([(200, _action_json())])
    b2 = cloud.CloudMultiBackend(openai_p, "gpt-test", _keys(1), post=fake2)
    b2.chat("vision", [{"role": "user", "content": "hi"}], max_tokens=600)
    body = fake2.calls[0]["body"]
    assert body["max_completion_tokens"] == 600
    assert "max_tokens" not in body and "temperature" not in body
    assert fake2.calls[0]["url"] == "https://api.openai.com/v1/chat/completions"

    openrouter = cloud.get_provider("openrouter")
    fake3 = FakePost([(200, _action_json())])
    b3 = cloud.CloudMultiBackend(openrouter, "nvidia/nemotron-3.5-super-vl:free", _keys(1), post=fake3)
    b3.chat("vision", [{"role": "user", "content": "hi"}])
    assert fake3.calls[0]["headers"]["X-Title"] == "Sidekick"


def test_disabled_or_missing_keys_means_not_ready():
    b = cloud.CloudMultiBackend(GEMINI, "gemini-3.8-flash", [])
    assert b.ready is False and "no enabled key" in (b.error or "")
    b2 = cloud.CloudMultiBackend(GEMINI, "", _keys(1))
    assert b2.ready is False


def test_content_list_and_empty_choices():
    payload = json.dumps({"choices": [{"message": {"content": [{"text": "a"}, {"text": "b"}]}}]})
    assert cloud.CloudMultiBackend._extract_content(payload) == "ab"
    with pytest.raises(Exception):
        cloud.CloudMultiBackend._extract_content(json.dumps({"choices": []}))


# --- live test endpoints -----------------------------------------------------

def test_test_key_ok_vision():
    fake = FakePost([(200, _ok_answer("red"))])
    res = cloud.test_key({"provider": "gemini", "key": "k", "model": "gemini-3.8-flash"}, post=fake)
    assert res["ok"] is True and res["vision"] is True and res["kind"] == "ok"
    assert "saw the test image" in res["message"]
    body = fake.calls[0]["body"]
    content = body["messages"][0]["content"]
    assert content[0]["type"] == "text"
    assert content[1]["image_url"]["url"].startswith("data:image/png;base64,")
    png = base64.b64decode(content[1]["image_url"]["url"].split(",", 1)[1])
    assert png[:8] == b"\x89PNG\r\n\x1a\n" and len(png) > 30


def test_test_key_wrong_color():
    fake = FakePost([(200, _ok_answer("purple"))])
    res = cloud.test_key({"provider": "groq", "key": "k"}, post=fake)
    assert res["ok"] is True and res["vision"] is False and res["kind"] == "wrong_answer"
    assert "did not name the test image color" in res["message"]
    assert fake.calls[0]["body"]["model"] == "qwen/qwen3.8-27b"


def test_test_key_auth_and_network_failures():
    res = cloud.test_key({"provider": "gemini", "key": "bad"}, post=FakePost([(401, '{"error":{"message":"API key not valid"}}')]))
    assert res["ok"] is False and res["kind"] == "auth"
    assert "rejected this key" in res["message"]
    res2 = cloud.test_key({"provider": "gemini", "key": "bad"}, post=FakePost([ConnectionError("no route")]))
    assert res2["ok"] is False and res2["kind"] == "network" and "Could not reach" in res2["message"]
    res3 = cloud.test_key({"provider": "gemini", "key": ""})
    assert res3["ok"] is False and res3["kind"] == "auth"
    res4 = cloud.test_key({"provider": "custom", "key": "k", "base_url": "", "model": "x"})
    assert res4["ok"] is False and res4["kind"] == "bad_request"


def test_list_models():
    fake_get = lambda url, headers, timeout=20.0: (200, json.dumps({"data": [{"id": "b-model"}, {"id": "a-model"}]}))
    res = cloud.list_models({"provider": "openai", "key": "k"}, get=fake_get)
    assert res["ok"] is True and res["models"] == ["a-model", "b-model"]
    # Gemini-style {"models": [{"name": "models/x"}]}
    fake_get2 = lambda url, headers, timeout=20.0: (200, json.dumps({"models": [{"name": "models/gem"}]}))
    res2 = cloud.list_models({"provider": "gemini", "key": "k"}, get=fake_get2)
    assert res2["models"] == ["gem"]
    fake_get3 = lambda url, headers, timeout=20.0: (401, '{"error":{"message":"bad key"}}')
    res3 = cloud.list_models({"provider": "openai", "key": "k"}, get=fake_get3)
    assert res3["ok"] is False and "rejected this key" in res3["message"]


# --- engine config + endpoints ----------------------------------------------

def test_engine_cloud_config_ready_and_off(monkeypatch):
    monkeypatch.delenv("SIDEKICK_MOCK", raising=False)
    monkeypatch.delenv("SIDEKICK_ALLOW_MOCK", raising=False)
    monkeypatch.delenv("SIDEKICK_BACKEND", raising=False)
    monkeypatch.setenv("SIDEKICK_OLLAMA_URL", "http://127.0.0.1:1")
    eng = Engine()
    eng.set_cloud({"active": True, "provider": "gemini", "model": "gemini-3.8-flash", "keys": _keys(2)})
    info = eng.info()
    assert info["name"] == "cloud" and info["ready"] is True
    # No enabled keys -> cloud not ready with a clear error.
    eng.set_cloud({"active": True, "provider": "gemini", "model": "gemini-3.8-flash", "keys": []})
    info = eng.info()
    assert info["name"] == "cloud" and info["ready"] is False
    assert "no enabled key" in (info["error"] or "")
    # Unknown provider.
    eng.set_cloud({"active": True, "provider": "nope", "model": "x", "keys": _keys(1)})
    assert eng.info()["ready"] is False
    # Custom provider requires an https base URL.
    eng.set_cloud({"active": True, "provider": "custom", "model": "m", "base_url": "http://evil.test", "keys": _keys(1)})
    assert eng.info()["ready"] is False
    eng.set_cloud({"active": True, "provider": "custom", "model": "m", "base_url": "https://api.example.com/v1", "keys": _keys(1)})
    assert eng.info()["ready"] is True
    # Turning cloud off goes back to local detection.
    eng.set_cloud({"active": False})
    assert eng.info()["name"] != "cloud"


def test_cloud_endpoints_and_act_note(monkeypatch):
    server.reset_runtime()
    client = _client()
    # providers endpoint
    r = client.get("/cloud/providers")
    assert r.status_code == 200
    assert [p["id"] for p in r.json()["providers"]][:2] == ["gemini", "groq"]

    class Switch:
        def __init__(self):
            self.fn = None

        def __call__(self, url, headers, body, timeout=120.0):
            return self.fn(url, headers, body, timeout)

    switch = Switch()
    switch.fn = FakePost([])
    monkeypatch.setattr(cloud, "http_post", switch)
    # config endpoint with mock mode off shows the cloud backend
    monkeypatch.delenv("SIDEKICK_MOCK", raising=False)
    monkeypatch.delenv("SIDEKICK_ALLOW_MOCK", raising=False)
    monkeypatch.setenv("SIDEKICK_OLLAMA_URL", "http://127.0.0.1:1")
    cfg = {"active": True, "provider": "gemini", "model": "gemini-3.8-flash", "keys": _keys(2)}
    r = client.post("/cloud/config", json=cfg)
    assert r.status_code == 200 and r.json()["backend"]["name"] == "cloud" and r.json()["backend"]["ready"] is True
    # Keys must never be written to engine settings on disk.
    settings_file = os.environ.get("SIDEKICK_SETTINGS_FILE", "")
    if settings_file and os.path.exists(settings_file):
        assert "secret-key" not in open(settings_file, encoding="utf-8").read()

    # /act with key 1 rate-limited, key 2 working -> action + note
    switch.fn = FakePost([(429, "limit"), (200, _action_json())])
    r = client.post(
        "/act",
        json={"goal": "click save", "step": "click save", "mode": "act", "screenshot_b64": "", "screen": {"w": 1280, "h": 800}, "history": []},
    )
    data = r.json()
    assert data["action"] == "click"
    assert data.get("note") == "Gemini key 1 hit its limit, using key 2."

    # /plan fallback with all keys failing still returns a plan + note
    switch.fn = FakePost([(500, "boom"), (500, "boom")])
    r = client.post("/plan", json={"goal": "open notes and write hi", "history": []})
    data = r.json()
    assert data["steps"] and data.get("note", "").startswith("All 2 Gemini keys failed.")

    # live test + models endpoints use the (fake) provider
    switch.fn = FakePost([(200, _ok_answer("red"))])
    r = client.post("/cloud/test", json={"provider": "gemini", "key": "k", "model": "gemini-3.8-flash"})
    assert r.json()["ok"] is True and r.json()["vision"] is True
    monkeypatch.setattr(cloud, "http_get", lambda url, headers, timeout=20.0: (200, json.dumps({"data": [{"id": "m1"}]})))
    r = client.post("/cloud/models", json={"provider": "openai", "key": "k"})
    assert r.json()["ok"] is True and r.json()["models"] == ["m1"]

    # Switch off -> engine leaves cloud mode
    r = client.post("/cloud/config", json={"active": False})
    assert r.json()["backend"]["name"] != "cloud"
    server.reset_runtime()
