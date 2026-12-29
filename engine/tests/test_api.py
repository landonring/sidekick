import json
import os
from pathlib import Path

import pytest
from fastapi.testclient import TestClient

import backends
import models
import prompts
import risk
import server

TOKEN = "test-token"
HEADERS = {"X-Sidekick-Token": TOKEN}


@pytest.fixture(scope="module")
def client():
    with TestClient(server.app, headers=HEADERS) as c:
        yield c


# --- basic endpoints -------------------------------------------------------

def test_root(client):
    r = client.get("/")
    assert r.status_code == 200
    assert r.json()["name"] == "sidekick-engine"


def test_health(client):
    r = client.get("/health", headers={})  # public
    assert r.status_code == 200
    data = r.json()
    assert data["ok"] is True
    assert data["version"] == "0.1.0"
    assert data["backend"] == {"name": "mock", "ready": True, "error": None}
    hw = data["hardware"]
    assert set(hw.keys()) >= {"arch", "apple_silicon", "ram_gb", "chip"}
    assert isinstance(hw["apple_silicon"], bool)
    assert hw["ram_gb"] > 0


def test_auth_required():
    with TestClient(server.app) as c:
        assert c.get("/models").status_code == 401
        assert c.get("/models", headers={"X-Sidekick-Token": "wrong"}).status_code == 401
        assert c.post("/plan", json={"goal": "x"}).status_code == 401
        assert c.get("/health").status_code == 200
        assert c.get("/").status_code == 200
        assert c.get("/models", headers=HEADERS).status_code == 200


# --- models ----------------------------------------------------------------

def test_models_catalog(client):
    data = client.get("/models").json()
    assert data["backend"]["name"] == "mock"
    assert data["active"] == {
        "vision": "qwen3-vl-8b",
        "fast": "qwen3-vl-4b",
        "planner": "qwen3.5-4b",
        "stt": "whisper-small",
    }
    assert data["pull"]["state"] == "idle"
    ids = [m["id"] for m in data["catalog"]]
    assert "qwen3-vl-8b" in ids and "qwen3-vl-4b" in ids and "whisper-small" in ids
    kinds = {m["id"]: m["kind"] for m in data["catalog"]}
    assert kinds["qwen3-vl-8b"] == "vision"
    assert kinds["qwen3-vl-4b"] == "fast"
    assert kinds["qwen3.5-4b"] == "planner"
    assert kinds["whisper-small"] == "stt"
    for m in data["catalog"]:
        assert set(m.keys()) == {
            "id", "name", "kind", "size_gb", "installed", "recommended", "description", "license"
        }
        assert isinstance(m["installed"], bool)


def test_build_download_url():
    url = models.build_download_url("Qwen/Qwen3-VL-8B-Instruct-GGUF", "Qwen3VL-8B-Instruct-Q4_K_M.gguf")
    assert url == "https://huggingface.co/Qwen/Qwen3-VL-8B-Instruct-GGUF/resolve/main/Qwen3VL-8B-Instruct-Q4_K_M.gguf"
    url2 = models.build_download_url("Systran/faster-whisper-small", "model.bin", "v1")
    assert url2.endswith("/Systran/faster-whisper-small/resolve/v1/model.bin")


def test_installed_check(tmp_path):
    entry = models.get_entry("qwen3-vl-4b")
    assert entry is not None
    d = tmp_path / "qwen3-vl-4b"
    d.mkdir()
    assert models.is_installed(entry, tmp_path) is False
    for name in models.pull_files(entry):
        (d / name).write_bytes(b"x")
    assert models.is_installed(entry, tmp_path) is True
    # catalog() reflects the installed flag for the given base
    by_id = {m["id"]: m for m in models.catalog(tmp_path)}
    assert by_id["qwen3-vl-4b"]["installed"] is True
    assert by_id["qwen3-vl-8b"]["installed"] is False


def test_ollama_tag_helpers(monkeypatch):
    assert models.ollama_tag_for("qwen3-vl-8b") == "qwen3-vl:8b-instruct"
    assert models.ollama_tag_for("qwen3-vl-4b") == "qwen3-vl:4b-instruct"
    assert models.ollama_tag_for("whisper-small") == ""
    assert models.ollama_name_matches("qwen3-vl:8b-instruct", "qwen3-vl:8b-instruct")
    assert models.ollama_name_matches("qwen3-vl:4b-instruct-q4_K_M", "qwen3-vl:4b-instruct")
    assert not models.ollama_name_matches("qwen3-vl:4b", "qwen3-vl:8b-instruct")
    assert models.ollama_name_matches("qwen3-vl:4b-instruct-q4", "qwen3-vl:4b-instruct")
    assert not models.ollama_name_matches("qwen3-vl:4b", "qwen3-vl:4b-instruct")
    # Ollama checks stay off when a model dir override or mock mode is set (tests).
    monkeypatch.delenv("SIDEKICK_MOCK", raising=False)
    monkeypatch.setenv("SIDEKICK_MODELS_DIR", "/tmp/sidekick-not-real")
    assert models.ollama_installed_tags() is None


def test_ollama_honors_active_vision_model(monkeypatch):
    class FakeResp:
        def __init__(self, names):
            self._names = names

        def json(self):
            return {"models": [{"name": n} for n in self._names]}

    names = ["qwen3-vl:8b-instruct", "qwen3-vl:4b-instruct", "qwen3-vl:8b", "qwen3-vl:4b", "llama3.1:8b"]
    monkeypatch.setattr(backends.httpx, "get", lambda url, timeout=0.8: FakeResp(names))
    eng = backends.Engine()
    eng.set_active({"vision": "qwen3-vl-4b"})
    b = eng._try_ollama()
    assert b is not None and b.vision_model == "qwen3-vl:4b-instruct"
    eng.set_active({"vision": "qwen3-vl-8b"})
    b = eng._try_ollama()
    assert b is not None and b.vision_model == "qwen3-vl:8b-instruct"
    # If the picked tag is not installed, fall back to an installed vision model,
    # preferring fast non-thinking instruct builds over the old thinking tags.
    monkeypatch.setattr(backends.httpx, "get", lambda url, timeout=0.8: FakeResp(["qwen3-vl:4b", "qwen3-vl:8b"]))
    b = eng._try_ollama()
    assert b is not None and b.vision_model == "qwen3-vl:4b"
    # Never pick a plain qwen3-vl thinking tag when an instruct tag is present.
    monkeypatch.setattr(backends.httpx, "get", lambda url, timeout=0.8: FakeResp(["qwen3-vl:8b", "qwen3-vl:4b-instruct"]))
    b = eng._try_ollama()
    assert b is not None and b.vision_model == "qwen3-vl:4b-instruct"


def test_download_uses_ollama_when_no_llama_server(monkeypatch):
    entry = models.get_entry("qwen3-vl-4b")
    monkeypatch.setattr(models, "llama_server_binary", lambda: "")
    monkeypatch.setattr(models, "ollama_installed_tags", lambda force=False: ["qwen3-vl:4b"])
    assert models.PullManager._should_use_ollama(entry) is True
    monkeypatch.setattr(models, "llama_server_binary", lambda: "/usr/local/bin/llama-server")
    assert models.PullManager._should_use_ollama(entry) is False
    monkeypatch.setattr(models, "llama_server_binary", lambda: "")
    monkeypatch.setattr(models, "ollama_installed_tags", lambda force=False: None)
    assert models.PullManager._should_use_ollama(entry) is False
    assert models.PullManager._should_use_ollama(models.get_entry("whisper-small")) is False


def test_ollama_pull_flow(monkeypatch, tmp_path):
    def fake_urlopen(req, timeout=0):
        lines = [
            json.dumps({"status": "pulling manifest"}).encode(),
            json.dumps({"status": "pulling layer", "total": 100, "completed": 50}).encode(),
            json.dumps({"status": "success"}).encode(),
        ]

        class Resp:
            def __enter__(self):
                return iter(lines)

            def __exit__(self, *args):
                return False

        return Resp()

    monkeypatch.setenv("SIDEKICK_OLLAMA_URL", "http://127.0.0.1:9")
    monkeypatch.setattr(models.urllib.request, "urlopen", fake_urlopen)
    pulls = []

    def fake_tags(force=False):
        pulls.append(force)
        return ["qwen3-vl:4b"]

    monkeypatch.setattr(models, "ollama_installed_tags", fake_tags)
    entry = models.get_entry("qwen3-vl-4b")
    pm = models.PullManager()
    monkeypatch.setattr(models.PullManager, "_should_use_ollama", staticmethod(lambda e: True))
    pm._run(entry, tmp_path)
    st = pm.status()
    assert st["state"] == "done" and st["progress"] == 1.0
    assert "Download complete" in st["message"]
    # The cache is refreshed after a pull.
    assert True in pulls

    # An error line from Ollama becomes a clear error message.
    def err_urlopen(req, timeout=0):
        class Resp:
            def __enter__(self):
                return iter([json.dumps({"error": "pull model manifest: file does not exist"}).encode()])

            def __exit__(self, *args):
                return False

        return Resp()

    monkeypatch.setattr(models.urllib.request, "urlopen", err_urlopen)
    pm2 = models.PullManager()
    pm2._run(entry, tmp_path)
    st2 = pm2.status()
    assert st2["state"] == "error" and "Ollama download failed" in st2["message"]


def test_pull_unknown_model(client):
    r = client.post("/models/pull", json={"id": "does-not-exist"})
    assert r.status_code == 400


def test_set_active_validation(client):
    # The fast 4B vision model is a valid choice for the local vision role.
    r = client.post("/models/active", json={"vision": "qwen3-vl-4b"})
    assert r.status_code == 200
    assert r.json()["active"]["vision"] == "qwen3-vl-4b"
    r = client.post("/models/active", json={"vision": "llama3.1:8b"})  # not a model id
    assert r.status_code == 400
    r = client.post("/models/active", json={"vision": "qwen3.5-4b"})  # wrong kind
    assert r.status_code == 400
    r = client.post("/models/active", json={"nope": "qwen3.5-4b"})
    assert r.status_code == 400
    r = client.post("/models/active", json={"planner": "qwen3.5-4b"})
    assert r.status_code == 200
    assert r.json()["active"]["planner"] == "qwen3.5-4b"


def test_unload(client):
    assert client.post("/models/unload").json() == {"ok": True}


def test_set_active_cloud_configure_and_recover(monkeypatch):
    """A configured cloud key must be detected as the cloud backend (not mock)."""
    monkeypatch.delenv("SIDEKICK_MOCK", raising=False)
    monkeypatch.setenv("SIDEKICK_BACKEND", "cloud")
    monkeypatch.setenv("SIDEKICK_CLOUD_BASE_URL", "https://example.invalid/v1")
    monkeypatch.setenv("SIDEKICK_CLOUD_API_KEY", "test-key")
    monkeypatch.setenv("SIDEKICK_CLOUD_MODEL", "free-model")
    eng = server.backends.Engine()
    eng.configure(models.default_active(), {})
    b = eng.detect()
    assert b.name == "cloud" and b.ready is True
    # localhost/cloud URL join helper
    assert server.backends._chat_completions_url("https://example.invalid/v1/") == "https://example.invalid/v1/chat/completions"


def test_no_backend_reports_not_ready(monkeypatch):
    monkeypatch.delenv("SIDEKICK_MOCK", raising=False)
    monkeypatch.delenv("SIDEKICK_ALLOW_MOCK", raising=False)
    monkeypatch.setenv("SIDEKICK_BACKEND", "cloud")
    for k in ("SIDEKICK_CLOUD_BASE_URL", "SIDEKICK_CLOUD_API_KEY", "SIDEKICK_CLOUD_MODEL"):
        monkeypatch.delenv(k, raising=False)
    eng = server.backends.Engine()
    eng.configure(models.default_active(), {})
    eng.detect()
    # cloud is optional; with no key it is skipped and the engine reports "none"
    assert eng.ready is False
    assert eng.info()["name"] == "none"
    assert eng.info()["error"]


# --- plan ------------------------------------------------------------------

def test_plan_mock(client):
    r = client.post("/plan", json={"goal": "open notes and write hi", "history": []})
    assert r.status_code == 200
    data = r.json()
    assert data["summary"]
    assert len(data["steps"]) >= 2
    assert [s["id"] for s in data["steps"]] == list(range(1, len(data["steps"]) + 1))
    assert all(isinstance(s["title"], str) and s["title"] for s in data["steps"])


def test_plan_parse_valid_and_invalid():
    raw = '```json\n{"summary": "Do it", "steps": [{"id": 1, "title": "Open Notes"}, {"title": "Type hi"}]}\n```'
    plan = prompts.validate_plan(raw, "goal")
    assert plan["summary"] == "Do it"
    assert [s["id"] for s in plan["steps"]] == [1, 2]
    assert plan["steps"][1]["title"] == "Type hi"
    # garbage falls back to one step = goal
    fb = prompts.validate_plan("no json here", "open notes")
    assert fb == {"summary": "open notes", "steps": [{"id": 1, "title": "open notes"}]}
    # empty steps -> fallback
    fb2 = prompts.validate_plan({"summary": "s", "steps": []}, "goal")
    assert fb2["steps"][0]["title"] == "goal"
    # too many steps are capped
    many = {"summary": "s", "steps": [{"title": "s{}".format(i)} for i in range(20)]}
    assert len(prompts.validate_plan(many, "g")["steps"]) == 8


# --- act -------------------------------------------------------------------

def test_act_mock(client):
    first = client.post("/act", json={"goal": "g", "step": "s", "mode": "act", "history": []}).json()
    assert first["action"] == "click"
    assert first["x"] == 500 and first["y"] == 500
    second = client.post(
        "/act", json={"goal": "g", "step": "s", "mode": "act",
                      "history": [{"action": "click", "say": "x", "result": "ok"}]}
    ).json()
    assert second["action"] == "done"
    teach = client.post("/act", json={"goal": "g", "step": "s", "mode": "teach", "history": []}).json()
    assert teach["action"] == "annotate"
    assert set(teach["annotation"].keys()) == {"kind", "x", "y", "x2", "y2", "text"}


def test_parse_action_valid_json():
    a = prompts.validate_action('{"action": "click", "x": 100, "y": 200, "say": "Click"}', "act")
    assert a == {"action": "click", "x": 100, "y": 200, "say": "Click"}


def test_parse_action_fenced_json():
    raw = 'Here is my answer:\n```json\n{"action":"type","text":"hello world","say":"Typing"}\n```\nDone.'
    a = prompts.validate_action(raw, "act")
    assert a["action"] == "type"
    assert a["text"] == "hello world"


def test_parse_action_garbage_falls_back_to_ask():
    a = prompts.validate_action("I am not sure what to do.", "act")
    assert a["action"] == "ask"
    assert a["text"]
    b = prompts.validate_action('{"action": "fly_to_moon"}', "act")
    assert b["action"] == "ask"
    c = prompts.validate_action(None, "act")
    assert c["action"] == "ask"


def test_parse_action_aliases_and_point_list():
    a = prompts.validate_action('{"action": "double-click", "point": [250, 750]}', "act")
    assert a["action"] == "double_click"
    assert a["x"] == 250 and a["y"] == 750
    b = prompts.validate_action('{"action": "keystroke", "keys": "cmd + shift + n"}', "act")
    assert b["action"] == "hotkey"
    assert b["keys"] == ["cmd", "shift", "n"]


def test_parse_action_clamps_coordinates():
    a = prompts.validate_action('{"action":"click","x":5000,"y":-20}', "act")
    assert a["x"] == 1000 and a["y"] == 0
    b = prompts.validate_action('{"action":"drag","x":0,"y":0,"x2":9000,"y2":2000}', "act")
    assert b["x2"] == 1000 and b["y2"] == 1000


def test_parse_action_scroll_wait_and_validation():
    s = prompts.validate_action('{"action":"scroll","direction":"sideways","amount":999}', "act")
    assert s["direction"] == "down" and s["amount"] == 50
    assert "x" not in s and "y" not in s
    at = prompts.validate_action('{"action":"scroll","direction":"down","amount":8,"x":430,"y":620}', "act")
    assert at["direction"] == "down" and at["amount"] == 8 and at["x"] == 430 and at["y"] == 620
    w = prompts.validate_action('{"action":"wait","seconds":999}', "act")
    assert w["seconds"] == 10.0
    k = prompts.validate_action('{"action":"key","key":"bogus"}', "act")
    assert k["key"] == "enter"
    t = prompts.validate_action('{"action":"type","text":""}', "act")
    assert t["action"] == "ask"
    b = prompts.validate_action('{"action":"browser","command":"tabs.nope"}', "act")
    assert b["action"] == "ask"
    ok = prompts.validate_action('{"action":"browser","command":"tabs.list"}', "act")
    assert ok["action"] == "browser" and ok["command"] == "tabs.list" and ok["args"] == {}


def test_parse_action_annotation():
    a = prompts.validate_action(
        '{"action":"click","x":300,"y":400,"annotation":{"kind":"circle","x":280,"y":380,"x2":320,"y2":420,"text":"Here"}}',
        "act",
    )
    assert a["action"] == "click"
    assert a["annotation"]["kind"] == "circle"
    assert a["annotation"]["text"] == "Here"


def test_teach_mode_never_clicks_or_types():
    for raw in (
        '{"action":"click","x":100,"y":150,"say":"Click Save"}',
        '{"action":"type","text":"hello"}',
        '{"action":"hotkey","keys":["cmd","s"]}',
        '{"action":"browser","command":"tabs.close","args":{"tabId":1}}',
    ):
        out = prompts.validate_action(raw, "teach")
        assert out["action"] in ("annotate", "ask"), out
    # click becomes a box annotation around the target
    out = prompts.validate_action('{"action":"click","x":100,"y":150,"say":"Click Save"}', "teach")
    assert out["action"] == "annotate"
    assert out["annotation"]["x"] == 60 and out["annotation"]["y"] == 110
    assert out["annotation"]["x2"] == 140 and out["annotation"]["y2"] == 190
    # done becomes ask
    assert prompts.validate_action('{"action":"done"}', "teach")["action"] == "ask"


def test_build_act_messages_has_image():
    msgs = prompts.build_act_messages(
        {"goal": "open notes", "step": "open notes", "mode": "act",
         "screenshot_b64": "aGVsbG8=", "screen": {"w": 1280, "h": 800},
         "history": [{"action": "click", "say": "Notes", "result": "ok"}]}
    )
    assert msgs[0]["role"] == "system"
    assert msgs[1]["role"] == "user"
    parts = msgs[1]["content"]
    assert parts[0]["type"] == "text"
    assert "1280x800" in parts[0]["text"]
    assert "click: Notes [ok]" in parts[0]["text"]
    assert parts[1] == {"type": "image_url", "image_url": {"url": "data:image/jpeg;base64,aGVsbG8="}}


# --- verify ----------------------------------------------------------------

def test_verify_mock(client):
    r = client.post("/verify", json={"goal": "g", "step": "s", "before_b64": "", "after_b64": ""})
    assert r.status_code == 200
    data = r.json()
    assert data["done"] is True and data["reason"]


def test_verify_parse():
    assert prompts.validate_verify('{"done": false, "reason": "text not typed"}') == {
        "done": False, "reason": "text not typed"
    }
    assert prompts.validate_verify("garbage") == {"done": True, "reason": "assumed"}
    assert prompts.validate_verify('{"done": "yes"}')["done"] is True


def test_local_verify_pixel_diff():
    import base64
    import io
    from PIL import Image

    def png(color):
        buf = io.BytesIO()
        Image.new("RGB", (32, 32), color).save(buf, format="PNG")
        return base64.b64encode(buf.getvalue()).decode()

    black = png((0, 0, 0))
    white = png((255, 255, 255))
    assert backends.local_verify({"before_b64": black, "after_b64": black})["done"] is False
    assert backends.local_verify({"before_b64": black, "after_b64": white})["done"] is True
    assert backends.local_verify({"before_b64": "", "after_b64": ""}) == {"done": True, "reason": "assumed"}


def test_build_text_act_messages():
    msgs = prompts.build_text_act_messages(
        {"goal": "open weather", "step": "click forecast", "ui_text": '- button "10-Day" (620,210)', "history": []}
    )
    assert msgs[0]["role"] == "system" and "done" in msgs[0]["content"]
    assert '- button "10-Day"' in msgs[1]["content"]
    assert "ONE JSON object only" in msgs[0]["content"]
    # Controls stay in the prompt when long static text is trimmed.
    long_ui = "App: Long\n" + "\n".join(f'- text "row {i} filler filler filler" ({i},20)' for i in range(300)) + "\n- button \"Directions\" (120,80)\n"
    trimmed = prompts.build_text_act_messages({"goal": "go", "step": "click directions", "ui_text": long_ui})
    assert '- button "Directions"' in trimmed[1]["content"]
    assert len(trimmed[1]["content"]) < 5200
    assert prompts._trim_ui_for_act("short", 100) == "short"


def test_text_act_prompts_tell_model_to_focus_fields_and_keep_going():
    assert "text cursor" in prompts.TEXT_ACT_SYSTEM.lower()
    assert "click the text field" in prompts.TEXT_ACT_SYSTEM.lower()
    assert "do not return done" in prompts.TEXT_ACT_SYSTEM.lower()
    assert "not found:" in prompts.ANSWER_SYSTEM.lower()
    assert "driving time" in prompts.PLAN_SYSTEM.lower() or "route goals" in prompts.PLAN_SYSTEM.lower()


def test_quick_plan_splits_actions_without_model():
    plan = prompts.quick_plan(
        "Open Apple Maps and show me on Apple Maps how long it will take me to drive to Miami from here."
    )
    assert plan["summary"].startswith("Open Apple Maps")
    titles = [s["title"] for s in plan["steps"]]
    assert titles[0] == "Open Apple Maps"
    assert len(titles) == 2 and titles[1].startswith("Show me on Apple Maps")
    plan2 = prompts.quick_plan("Open Notes and write a note saying hello then open Calendar")
    assert [s["title"] for s in plan2["steps"]] == [
        "Open Notes", "Write a note saying hello", "Open Calendar"
    ]
    plan3 = prompts.quick_plan("Open Notes and TextEdit")
    assert [s["title"] for s in plan3["steps"]] == ["Open Notes and TextEdit"]
    # Comma-separated actions split, but a place name after a comma stays.
    plan4 = prompts.quick_plan("Open TextEdit, make a new document, and type Hello from Sidekick.")
    assert [s["title"] for s in plan4["steps"]] == [
        "Open TextEdit", "Make a new document", "Type Hello from Sidekick"
    ]
    plan5 = prompts.quick_plan("Get directions to Miami, Florida")
    assert [s["title"] for s in plan5["steps"]] == ["Get directions to Miami, Florida"]
    assert prompts.quick_plan("")["steps"][0]["id"] == 1


def test_fast_plan_only_for_slow_local_cpu(monkeypatch):
    monkeypatch.delenv("SIDEKICK_LLM_PLAN", raising=False)
    monkeypatch.setattr(server, "hardware_info", lambda: {"apple_silicon": False})
    assert server.fast_plan_enabled("ollama") is True
    assert server.fast_plan_enabled("llamacpp") is True
    assert server.fast_plan_enabled("cloud") is False
    assert server.fast_plan_enabled("mock") is False
    monkeypatch.setattr(server, "hardware_info", lambda: {"apple_silicon": True})
    assert server.fast_plan_enabled("ollama") is False
    monkeypatch.setenv("SIDEKICK_LLM_PLAN", "1")
    monkeypatch.setattr(server, "hardware_info", lambda: {"apple_silicon": False})
    assert server.fast_plan_enabled("ollama") is False


def test_validate_open_app():
    a = prompts.validate_action({"action": "open", "app": "Weather", "say": "Opening Weather."})
    assert a["action"] == "open_app" and a["app"] == "Weather"


def test_answer_prompt_contract():
    msgs = prompts.build_answer_messages(
        {"goal": "check rain", "ui_text": '- text "Thursday" = "Rain"'}
    )
    assert msgs[0]["role"] == "system" and "JSON" in msgs[0]["content"]
    assert "after scrolling" in msgs[0]["content"].lower()
    assert "after scrolling" in msgs[1]["content"].lower()
    assert '- text "Thursday"' in msgs[1]["content"]
    assert prompts.validate_answer('{"answer": "Yes, rain on Thursday."}') == {"answer": "Yes, rain on Thursday."}
    assert prompts.validate_answer("garbage") == {"answer": ""}
    # Long scrolled context keeps both the first screen and the newest rows.
    early = '- text "Today" = "Sunny"'
    late = '- text "Mon" = "Rain 75%"'
    big = prompts.build_answer_messages(
        {"goal": "rain", "ui_text": early + "\n" + "x" * 7000 + "\n" + late}
    )
    assert early in big[1]["content"] and late in big[1]["content"]
    assert len(big[1]["content"]) < 11000
    compact = prompts.build_answer_messages(
        {"goal": "rain", "ui_text": '- text "Mon" = "Rain 75%" (430,540)'}
    )
    assert '"Mon"' in compact[1]["content"] and "430" not in compact[1]["content"]


def test_prompts_tell_models_to_scroll_and_check_all_rows():
    assert "scroll down" in prompts.TEXT_ACT_SYSTEM.lower()
    assert "scroll down" in prompts.ACT_SYSTEM.lower()
    assert "scroll" in prompts.PLAN_SYSTEM.lower()
    assert "precipitation" in prompts.ANSWER_SYSTEM.lower()


def test_next_step_action_and_plan_context():
    a = prompts.validate_action('{"action":"next_step","say":"Playlist already open"}', "act")
    assert a == {"action": "next_step", "say": "Playlist already open"}
    alias = prompts.validate_action('{"action":"skip","say":"Done already"}', "act")
    assert alias["action"] == "next_step"
    payload = {
        "goal": "Play the bre install playlist",
        "step": "Click the playlist to open it",
        "step_index": 2,
        "plan": ["Open Spotify", "Search for bre install", "Click the playlist to open it", "Click play"],
        "ui_text": '- button "Search" (250,180)',
        "history": [],
    }
    user = prompts.build_text_act_messages(payload)[1]["content"]
    assert "1. [done] Open Spotify" in user
    assert "3. [current] Click the playlist to open it" in user
    assert "4. [next] Click play" in user
    assert "next_step" in prompts.TEXT_ACT_SYSTEM
    assert "next_step" in prompts.SCHEMA_TEXT
    assert "same click" in prompts.TEXT_ACT_SYSTEM.lower()
    vision_user = prompts.build_act_messages(payload)[1]["content"][0]["text"]
    assert "3. [current] Click the playlist to open it" in vision_user


# --- risk ------------------------------------------------------------------

@pytest.mark.parametrize(
    "action,expected",
    [
        ({"action": "click", "x": 100, "y": 200, "say": "Click the Notes icon"}, False),
        ({"action": "type", "text": "hello world", "say": "Type a greeting"}, False),
        ({"action": "type", "text": "buy now", "say": "Type an order"}, True),
        ({"action": "click", "x": 1, "y": 2, "say": "Click Delete"}, True),
        ({"action": "key", "key": "delete", "say": "Remove the text"}, True),
        ({"action": "hotkey", "keys": ["cmd", "q"], "say": "Quit"}, True),
        ({"action": "browser", "command": "tabs.close", "args": {"tabId": 3}}, True),
        ({"action": "browser", "command": "tabs.list", "args": {}}, False),
        ({"action": "ask", "text": "Should I delete this?"}, False),
        ({"action": "done", "say": "All finished"}, False),
    ],
)
def test_risk_rules(action, expected):
    out = risk.check_risk(action, "goal")
    assert out["risky"] is expected, out


def test_risk_endpoint(client):
    r = client.post("/risk", json={"action": {"action": "type", "text": "pay now"}, "goal": "checkout"})
    data = r.json()
    assert data["risky"] is True
    assert "payment or purchase" in data["reasons"]
    r2 = client.post("/risk", json={"action": {"action": "click", "x": 10, "y": 10, "say": "Open"}, "goal": "open"})
    assert r2.json() == {"risky": False, "reasons": []}


# --- stt -------------------------------------------------------------------

def test_stt_status_mock(client):
    data = client.get("/stt/status").json()
    assert data["ready"] is False
    assert data["model"] is None
    assert "mock" in (data["error"] or "").lower()


def test_stt_mock_returns_empty(client):
    r = client.post(
        "/stt",
        files={"audio": ("chunk.webm", b"not-real-audio", "audio/webm")},
        data={"final": "1"},
    )
    assert r.status_code == 200
    assert r.json() == {"text": "", "final": True}


# --- 404 / errors ----------------------------------------------------------

def test_unknown_route(client):
    assert client.get("/nope").status_code == 404
