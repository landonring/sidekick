#!/usr/bin/env python3
"""Create or repair the engine virtual environment.

Called by the Sidekick app on first launch (and by install.sh).
Prints the venv Python path on success. Errors go to stderr with exit code 1.

Usage:
  python3 engine/bootstrap.py --app-dir /path/to/engine [--force]

Env:
  SIDEKICK_PYTHON        preferred Python interpreter
  SIDEKICK_APP_SUPPORT   app data folder (default ~/Library/Application Support/Sidekick)
"""
from __future__ import annotations

import argparse
import hashlib
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path


def app_support_dir() -> Path:
    env = os.environ.get("SIDEKICK_APP_SUPPORT")
    if env:
        return Path(env).expanduser()
    return Path.home() / "Library" / "Application Support" / "Sidekick"


def find_python() -> str:
    candidates = []
    env_py = os.environ.get("SIDEKICK_PYTHON", "").strip()
    if env_py:
        candidates.append(env_py)
    for name in ("python3.13", "python3.12", "python3.11", "python3.10", "python3"):
        found = shutil.which(name)
        if found:
            candidates.append(found)
    candidates.append("/usr/bin/python3")
    for cand in candidates:
        if not cand:
            continue
        if os.path.sep in cand and not (os.path.isfile(cand) and os.access(cand, os.X_OK)):
            continue
        try:
            r = subprocess.run(
                [cand, "-c", "import sys; raise SystemExit(0 if sys.version_info >= (3, 9) else 1)"],
                capture_output=True, timeout=15,
            )
        except Exception:  # noqa: BLE001
            continue
        if r.returncode == 0:
            return cand
    raise RuntimeError("No Python 3.9+ interpreter found. Set SIDEKICK_PYTHON.")


def pip_install(venv_python: Path, req: Path, extra_args=()) -> int:
    cmd = [
        str(venv_python),
        "-m",
        "pip",
        "install",
        "--no-input",
        "--disable-pip-version-check",
        "-q",
    ]
    cmd.extend(extra_args)
    cmd.extend(["-r", str(req)])
    return subprocess.run(cmd, stdout=sys.stderr).returncode


def install_optional(
    venv_python: Path,
    req: Path,
    venv_dir: Path,
    prefix: str,
    label: str,
    warning: str,
    force: bool,
) -> None:
    """Install one optional requirements file and never fail the bootstrap."""
    if not req.is_file():
        return
    req_hash = hashlib.sha256(req.read_bytes()).hexdigest()
    stamp = venv_dir / (prefix + ".sha256")
    attempt = venv_dir / (prefix + ".attempt")
    installed_hash = stamp.read_text().strip() if stamp.is_file() else ""
    if not force and installed_hash == req_hash:
        return
    recently_failed = False
    try:
        parts = attempt.read_text().split()
        if len(parts) == 2 and parts[0] == req_hash:
            recently_failed = (time.time() - float(parts[1])) < 600
    except Exception:  # noqa: BLE001
        recently_failed = False
    if recently_failed and not force:
        print("Skipping {} install (failed recently).".format(label), file=sys.stderr)
        return
    print("Installing {} packages...".format(label), file=sys.stderr)
    # Short timeout so an offline Mac does not stall engine start.
    code = pip_install(venv_python, req, ["--retries", "0", "--timeout", "15"])
    if code == 0:
        stamp.write_text(req_hash + "\n")
        try:
            attempt.unlink()
        except OSError:
            pass
        return
    try:
        attempt.write_text("{} {:.0f}\n".format(req_hash, time.time()))
    except OSError:
        pass
    print(warning, file=sys.stderr)


def main() -> int:
    parser = argparse.ArgumentParser(description="Set up the Sidekick engine venv")
    parser.add_argument("--app-dir", default=str(Path(__file__).resolve().parent))
    parser.add_argument("--force", action="store_true")
    args = parser.parse_args()

    engine_dir = Path(args.app_dir).expanduser().resolve()
    req = engine_dir / "requirements.txt"
    if not req.is_file():
        print("requirements.txt not found in {}".format(engine_dir), file=sys.stderr)
        return 1

    support = app_support_dir()
    venv_dir = support / "engine-venv"
    venv_python = venv_dir / "bin" / "python"
    stamp = venv_dir / ".requirements.sha256"
    req_hash = hashlib.sha256(req.read_bytes()).hexdigest()

    if not (venv_python.is_file() and os.access(str(venv_python), os.X_OK)) or args.force:
        base = find_python()
        support.mkdir(parents=True, exist_ok=True)
        if venv_dir.exists():
            if args.force:
                shutil.rmtree(venv_dir)
            else:
                # Broken venv: remove and rebuild.
                shutil.rmtree(venv_dir)
        print("Creating venv with {}...".format(base), file=sys.stderr)
        r = subprocess.run([base, "-m", "venv", str(venv_dir)])
        if r.returncode != 0 or not venv_python.is_file():
            print("Could not create the venv.", file=sys.stderr)
            return 1
        try:
            stamp.unlink()
        except OSError:
            pass

    installed_hash = stamp.read_text().strip() if stamp.is_file() else ""
    if args.force or installed_hash != req_hash or not (venv_dir / ".installed").is_file():
        print("Installing engine packages...", file=sys.stderr)
        if pip_install(venv_python, req) != 0:
            print("pip install failed.", file=sys.stderr)
            return 1
        stamp.write_text(req_hash + "\n")
        (venv_dir / ".installed").write_text("ok\n")

    # Optional speech-to-text and text-to-speech packages. A failure here must
    # not block the app; after a failure, wait 10 minutes before trying again
    # on the same file hash.
    install_optional(
        venv_python,
        engine_dir / "requirements-stt.txt",
        venv_dir,
        ".stt",
        "speech-to-text",
        "Warning: speech-to-text packages did not install. Voice stays off; text tasks still work.",
        args.force,
    )
    install_optional(
        venv_python,
        engine_dir / "requirements-tts.txt",
        venv_dir,
        ".tts",
        "text-to-speech",
        "Warning: text-to-speech packages did not install. Spoken replies stay off; text tasks still work.",
        args.force,
    )

    print(str(venv_python))
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception as exc:  # noqa: BLE001
        print("bootstrap error: {}".format(exc), file=sys.stderr)
        sys.exit(1)
