"""Check response shapes against docs/CONTRACTS.md."""
from fastapi.testclient import TestClient

import server

HEADERS = {"X-Sidekick-Token": "test-token"}


def test_health_shape():
    with TestClient(server.app, headers=HEADERS) as c:
        d = c.get("/health").json()
    assert set(d.keys()) == {"ok", "version", "hardware", "backend"}
    assert set(d["hardware"].keys()) == {"arch", "apple_silicon", "ram_gb", "chip"}
    assert set(d["backend"].keys()) == {"name", "ready", "error"}


def test_models_shape():
    with TestClient(server.app, headers=HEADERS) as c:
        d = c.get("/models").json()
    assert set(d.keys()) == {"backend", "active", "catalog", "pull"}
    assert set(d["active"].keys()) == {"vision", "fast", "planner", "stt"}
    assert set(d["pull"].keys()) == {"id", "state", "progress", "message"}
    assert set(d["backend"].keys()) == {"name", "ready", "error"}
    for m in d["catalog"]:
        assert set(m.keys()) == {
            "id", "name", "kind", "size_gb", "installed", "recommended", "description", "license"
        }


def test_plan_shape():
    with TestClient(server.app, headers=HEADERS) as c:
        d = c.post("/plan", json={"goal": "open notes and write hi"}).json()
    assert set(d.keys()) == {"summary", "steps"}
    assert isinstance(d["steps"], list) and d["steps"]
    for s in d["steps"]:
        assert set(s.keys()) == {"id", "title"}


def test_act_shape():
    with TestClient(server.app, headers=HEADERS) as c:
        d = c.post("/act", json={"goal": "g", "step": "s", "mode": "act",
                                 "screenshot_b64": "", "screen": {"w": 1280, "h": 800}, "history": []}).json()
    assert "action" in d
    assert d["action"] in {
        "click", "double_click", "right_click", "drag", "scroll", "type", "key", "hotkey",
        "wait", "done", "next_step", "ask", "browser", "annotate", "open_app",
    }
    if d["action"] == "click":
        assert set(d.keys()) == {"action", "x", "y", "say"}


def test_verify_shape():
    with TestClient(server.app, headers=HEADERS) as c:
        d = c.post("/verify", json={"goal": "g", "step": "s", "before_b64": "", "after_b64": ""}).json()
    assert set(d.keys()) == {"done", "reason"}
    assert isinstance(d["done"], bool)


def test_risk_shape():
    with TestClient(server.app, headers=HEADERS) as c:
        d = c.post("/risk", json={"action": {"action": "click", "x": 1, "y": 2, "say": "ok"}, "goal": "g"}).json()
    assert set(d.keys()) == {"risky", "reasons"}
    assert isinstance(d["risky"], bool)
    assert isinstance(d["reasons"], list)


def test_stt_shapes():
    with TestClient(server.app, headers=HEADERS) as c:
        s = c.get("/stt/status").json()
        r = c.post(
            "/stt",
            files={"audio": ("a.webm", b"x", "audio/webm")},
            data={"final": "0"},
        ).json()
    assert set(s.keys()) == {"ready", "model", "error"}
    assert isinstance(s["ready"], bool)
    assert set(r.keys()) == {"text", "final"}
    assert r["final"] is False
