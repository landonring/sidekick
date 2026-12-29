"""Model catalog, installed checks, and Hugging Face downloads.

The catalog names real Hugging Face repos and files (checked December 2026).
Downloads go to ``~/Library/Application Support/Sidekick/models/<id>/``
(override with env ``SIDEKICK_MODELS_DIR``).
"""
from __future__ import annotations

import json
import os
import shutil
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any, Dict, List, Optional

APP_NAME = "Sidekick"
HF_BASE = "https://huggingface.co"

CATALOG: List[Dict[str, Any]] = [
    {
        "id": "qwen3-vl-8b",
        "name": "Qwen3-VL 8B",
        "kind": "vision",
        "size_gb": 6.4,
        "license": "Apache-2.0",
        "recommended": True,
        "description": "Best click accuracy on normal Mac apps. Needs 16 GB RAM or more. About 3-4 s per step on Apple Silicon.",
        "repo": "Qwen/Qwen3-VL-8B-Instruct-GGUF",
        "files": [
            "Qwen3VL-8B-Instruct-Q4_K_M.gguf",
            "mmproj-Qwen3VL-8B-Instruct-F16.gguf",
        ],
        "mmproj": "mmproj-Qwen3VL-8B-Instruct-F16.gguf",
    },
    {
        "id": "qwen3-vl-4b",
        "name": "Qwen3-VL 4B (fast)",
        "kind": "fast",
        "size_gb": 3.9,
        "license": "Apache-2.0",
        "recommended": True,
        "description": "Fast mode. About 2.3 s per step. Good on smaller Macs.",
        "repo": "Qwen/Qwen3-VL-4B-Instruct-GGUF",
        "files": [
            "Qwen3VL-4B-Instruct-Q4_K_M.gguf",
            "mmproj-Qwen3VL-4B-Instruct-F16.gguf",
        ],
        "mmproj": "mmproj-Qwen3VL-4B-Instruct-F16.gguf",
    },
    {
        "id": "qwen3.5-4b",
        "name": "Qwen3.5 4B (planner)",
        "kind": "planner",
        "size_gb": 3.3,
        "license": "Apache-2.0",
        "recommended": False,
        "description": "Small text model that writes the step plan. Optional: the app works without it.",
        "repo": "unsloth/Qwen3.5-4B-GGUF",
        "files": ["Qwen3.5-4B-Q4_K_M.gguf"],
        "mmproj": None,
    },
    {
        "id": "whisper-small",
        "name": "Whisper Small (voice)",
        "kind": "stt",
        "size_gb": 0.5,
        "license": "MIT",
        "recommended": False,
        "description": "Local speech-to-text for voice control. Needs faster-whisper or mlx-whisper (optional extras).",
        "repo": "Systran/faster-whisper-small",
        "files": ["config.json", "model.bin", "tokenizer.json", "vocabulary.txt"],
        "mmproj": None,
    },
]

KINDS = ("vision", "fast", "planner", "stt")
DEFAULT_ACTIVE: Dict[str, str] = {
    "vision": "qwen3-vl-8b",
    "fast": "qwen3-vl-4b",
    "planner": "qwen3.5-4b",
    "stt": "whisper-small",
}

# When Ollama is the model runner (no llama-server binary), the Download button
# pulls these Ollama library tags and installed checks look at Ollama's list.
# Use the -instruct tags: the plain qwen3-vl Ollama tags are thinking builds
# that can spend minutes in hidden reasoning before answering.
OLLAMA_TAGS: Dict[str, str] = {
    "qwen3-vl-8b": "qwen3-vl:8b-instruct",
    "qwen3-vl-4b": "qwen3-vl:4b-instruct",
}
_OLLAMA_CACHE: Dict[str, Any] = {"at": 0.0, "names": None}


def ollama_base_url() -> str:
    return os.environ.get("SIDEKICK_OLLAMA_URL", "http://127.0.0.1:11434").rstrip("/")


def ollama_enabled() -> bool:
    """Use Ollama for model checks in the real app only (not tests/mock)."""
    if os.environ.get("SIDEKICK_MOCK") == "1":
        return False
    if os.environ.get("SIDEKICK_MODELS_DIR"):
        return False
    return os.environ.get("SIDEKICK_OLLAMA_DISABLE") != "1"


def ollama_installed_tags(force: bool = False) -> Optional[List[str]]:
    """Names installed in Ollama, or None when Ollama is not reachable."""
    if not ollama_enabled():
        return None
    now = time.monotonic()
    if not force and now - float(_OLLAMA_CACHE["at"]) < 2.0:
        return _OLLAMA_CACHE["names"]
    names: Optional[List[str]] = None
    try:
        with urllib.request.urlopen(ollama_base_url() + "/api/tags", timeout=0.8) as resp:
            data = json.loads(resp.read().decode("utf-8"))
        names = [
            str(m.get("name") or "")
            for m in data.get("models", [])
            if isinstance(m, dict)
        ]
    except Exception:  # noqa: BLE001
        names = None
    _OLLAMA_CACHE["at"] = now
    _OLLAMA_CACHE["names"] = names
    return names


def ollama_name_matches(name: str, tag: str) -> bool:
    n = (name or "").lower()
    t = (tag or "").lower()
    if not n or not t:
        return False
    if n == t or n == t + ":latest":
        return True
    return n.startswith(t + "-")


def ollama_tag_for(model_id: str) -> str:
    return OLLAMA_TAGS.get(model_id, "")


def is_ollama_installed(entry: Dict[str, Any]) -> bool:
    tag = ollama_tag_for(str(entry.get("id") or ""))
    if not tag:
        return False
    names = ollama_installed_tags()
    if not names:
        return False
    return any(ollama_name_matches(n, tag) for n in names)


def llama_server_binary() -> str:
    binary = os.environ.get("SIDEKICK_LLAMA_SERVER", "").strip()
    if binary and Path(binary).is_file():
        return binary
    which = shutil.which("llama-server")
    if which:
        return which
    candidate = app_support_dir() / "bin" / "llama-server"
    if candidate.is_file() and os.access(str(candidate), os.X_OK):
        return str(candidate)
    return ""


def app_support_dir() -> Path:
    """App data folder. Env SIDEKICK_APP_SUPPORT overrides (used by tests)."""
    override = os.environ.get("SIDEKICK_APP_SUPPORT")
    if override:
        return Path(override).expanduser()
    return Path.home() / "Library" / "Application Support" / APP_NAME


def models_dir() -> Path:
    override = os.environ.get("SIDEKICK_MODELS_DIR")
    if override:
        return Path(override).expanduser()
    return app_support_dir() / "models"


def get_entry(model_id: str) -> Optional[Dict[str, Any]]:
    for entry in CATALOG:
        if entry["id"] == model_id:
            return entry
    return None


def build_download_url(repo: str, filename: str, revision: str = "main") -> str:
    """Pure function: Hugging Face URL for one file."""
    return "{}/{}/resolve/{}/{}".format(HF_BASE, repo, revision, filename)


def pull_files(entry: Dict[str, Any]) -> List[str]:
    return list(entry.get("files") or [])


def model_dir(model_id: str, base: Optional[Path] = None) -> Path:
    return (base or models_dir()) / model_id


def is_installed(
    entry: Dict[str, Any], base: Optional[Path] = None, check_ollama: bool = False
) -> bool:
    root = model_dir(entry["id"], base)
    files = pull_files(entry)
    if files:
        complete = True
        for name in files:
            p = root / name
            if not p.is_file() or p.stat().st_size <= 0:
                complete = False
                break
        if complete:
            return True
    if check_ollama and is_ollama_installed(entry):
        return True
    return False


def catalog(base: Optional[Path] = None) -> List[Dict[str, Any]]:
    out: List[Dict[str, Any]] = []
    root = base or models_dir()
    check_ollama = base is None
    for entry in CATALOG:
        out.append(
            {
                "id": entry["id"],
                "name": entry["name"],
                "kind": entry["kind"],
                "size_gb": entry["size_gb"],
                "installed": is_installed(entry, root, check_ollama=check_ollama),
                "recommended": entry["recommended"],
                "description": entry["description"],
                "license": entry["license"],
            }
        )
    return out


def default_active() -> Dict[str, str]:
    return dict(DEFAULT_ACTIVE)


class PullError(Exception):
    pass


class PullManager:
    """Downloads one model at a time in a background thread."""

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._state: Dict[str, Any] = {
            "id": None,
            "state": "idle",
            "progress": 0.0,
            "message": "",
        }
        self._thread: Optional[threading.Thread] = None

    def status(self) -> Dict[str, Any]:
        with self._lock:
            return dict(self._state)

    def start(self, entry: Dict[str, Any], base: Optional[Path] = None) -> None:
        with self._lock:
            if self._state["state"] == "downloading":
                raise PullError("A download is already running: {}".format(self._state["id"]))
            self._state = {
                "id": entry["id"],
                "state": "downloading",
                "progress": 0.0,
                "message": "Starting download...",
            }
        self._thread = threading.Thread(
            target=self._run, args=(entry, base or models_dir()), daemon=True
        )
        self._thread.start()

    def _set(self, **kw: Any) -> None:
        with self._lock:
            self._state.update(kw)

    @staticmethod
    def _should_use_ollama(entry: Dict[str, Any]) -> bool:
        """Use Ollama for vision models when there is no llama-server binary."""
        if not ollama_tag_for(str(entry.get("id") or "")):
            return False
        if llama_server_binary():
            return False
        return ollama_installed_tags() is not None

    def _run_ollama(self, entry: Dict[str, Any]) -> None:
        tag = ollama_tag_for(entry["id"])
        self._set(message="Downloading {} with Ollama...".format(tag))
        body = json.dumps({"name": tag, "stream": True}).encode("utf-8")
        req = urllib.request.Request(
            ollama_base_url() + "/api/pull",
            data=body,
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        try:
            with urllib.request.urlopen(req, timeout=900) as resp:
                for raw in resp:
                    line = raw.decode("utf-8", "replace").strip()
                    if not line:
                        continue
                    try:
                        msg = json.loads(line)
                    except ValueError:
                        continue
                    if not isinstance(msg, dict):
                        continue
                    if msg.get("error"):
                        raise PullError("Ollama download failed: {}".format(msg["error"]))
                    status = str(msg.get("status") or "Downloading")
                    total = msg.get("total")
                    done = msg.get("completed")
                    if isinstance(total, (int, float)) and total > 0 and isinstance(done, (int, float)):
                        p = min(1.0, max(0.0, float(done) / float(total)))
                        # Ollama sends several layers; keep progress monotonic-ish
                        # under the previous value and let "done" finish at 100%.
                        prev = float(self.status().get("progress") or 0.0)
                        self._set(progress=round(min(1.0, max(prev, p * 0.99)), 4), message="Downloading {} ({})".format(tag, status))
                    else:
                        self._set(message="Downloading {} ({})".format(tag, status))
        except PullError:
            raise
        except urllib.error.HTTPError as exc:
            raise PullError("Ollama download failed ({}): {}".format(exc.code, tag))
        except Exception as exc:  # noqa: BLE001
            raise PullError("Ollama download failed: {}".format(exc))
        finally:
            ollama_installed_tags(force=True)

    def _run(self, entry: Dict[str, Any], base: Path) -> None:
        dest_dir = base / entry["id"]
        files = pull_files(entry)
        if self._should_use_ollama(entry):
            try:
                self._run_ollama(entry)
                self._set(state="done", progress=1.0, message="Download complete.")
            except Exception as exc:  # noqa: BLE001 - report any failure to the UI
                self._set(state="error", message=str(exc))
            return
        try:
            dest_dir.mkdir(parents=True, exist_ok=True)
            total = len(files)
            for idx, name in enumerate(files):
                dest = dest_dir / name
                if dest.is_file() and dest.stat().st_size > 0:
                    continue
                url = build_download_url(entry["repo"], name)
                self._set(
                    message="Downloading {} ({}/{})".format(name, idx + 1, total)
                )

                def progress(frac: float, _idx: int = idx, _name: str = name) -> None:
                    p = (_idx + max(0.0, min(1.0, frac))) / max(1, total)
                    self._set(
                        progress=round(p, 4),
                        message="Downloading {} ({}/{})".format(_name, _idx + 1, total),
                    )

                self._download(url, dest, progress)
            self._set(state="done", progress=1.0, message="Download complete.")
        except Exception as exc:  # noqa: BLE001 - report any failure to the UI
            self._set(state="error", message=str(exc))

    @staticmethod
    def _download(url: str, dest: Path, progress_cb) -> None:
        part = dest.with_name(dest.name + ".part")
        req = urllib.request.Request(
            url, headers={"User-Agent": "Sidekick/0.1 (+https://github.com/landonring/sidekick)"}
        )
        try:
            with urllib.request.urlopen(req, timeout=60) as resp:
                length = resp.headers.get("Content-Length")
                total = int(length) if length and length.isdigit() else 0
                done = 0
                with open(part, "wb") as fh:
                    while True:
                        chunk = resp.read(1024 * 1024)
                        if not chunk:
                            break
                        fh.write(chunk)
                        done += len(chunk)
                        if total:
                            progress_cb(done / total)
            if part.stat().st_size <= 0:
                raise PullError("Empty download: {}".format(url))
            os.replace(part, dest)
        except urllib.error.HTTPError as exc:
            try:
                part.unlink()
            except OSError:
                pass
            raise PullError("Download failed ({}): {}".format(exc.code, url))
        except Exception:
            try:
                part.unlink()
            except OSError:
                pass
            raise
