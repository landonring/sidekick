"""Test setup: force mock mode, temp dirs, and a test token before importing server."""
import os
import sys
import tempfile
from pathlib import Path

ENGINE_DIR = Path(__file__).resolve().parents[1]
if str(ENGINE_DIR) not in sys.path:
    sys.path.insert(0, str(ENGINE_DIR))

_TMP = tempfile.mkdtemp(prefix="sidekick-engine-test-")
os.environ["SIDEKICK_MOCK"] = "1"
os.environ["SIDEKICK_TOKEN"] = "test-token"
os.environ["SIDEKICK_APP_SUPPORT"] = _TMP
os.environ["SIDEKICK_MODELS_DIR"] = os.path.join(_TMP, "models")
os.environ["SIDEKICK_SETTINGS_FILE"] = os.path.join(_TMP, "engine-settings.json")
os.environ.pop("SIDEKICK_ALLOW_MOCK", None)
os.environ.pop("SIDEKICK_CLOUD_BASE_URL", None)
os.environ.pop("SIDEKICK_CLOUD_API_KEY", None)
os.environ.pop("SIDEKICK_CLOUD_MODEL", None)
