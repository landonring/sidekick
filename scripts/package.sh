#!/bin/sh
# Package Sidekick.app into release files with stable names.
#
# Usage: scripts/package.sh [version]
# Reads:  app/src-tauri/target/release/bundle/macos/Sidekick.app
#         app/src-tauri/target/release/bundle/dmg/*.dmg
# Writes: dist-artifacts/Sidekick_<version>_<arch>.app.zip
#         dist-artifacts/Sidekick_<version>_<arch>.dmg
#
# Runs after `npx tauri build` (in app/) in CI or on a local Mac.

set -eu

VERSION="${1:-0.1.0}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BUNDLE="$ROOT/app/src-tauri/target/release/bundle"
APP="$BUNDLE/macos/Sidekick.app"
OUT="$ROOT/dist-artifacts"

case "$(uname -m)" in
  arm64|aarch64) ARCH="aarch64" ;;
  x86_64|amd64)  ARCH="x64" ;;
  *) echo "Unsupported architecture: $(uname -m)" >&2; exit 1 ;;
esac

if [ ! -d "$APP" ]; then
  echo "Missing $APP. Run 'npx tauri build' in app/ first." >&2
  exit 1
fi

mkdir -p "$OUT"
rm -f "$OUT/Sidekick_${VERSION}_${ARCH}.app.zip" "$OUT/Sidekick_${VERSION}_${ARCH}.dmg"

# Zip the .app with ditto so macOS metadata and symlinks stay intact.
ditto -c -k --sequesterRsrc --keepParent "$APP" "$OUT/Sidekick_${VERSION}_${ARCH}.app.zip"
echo "Created $OUT/Sidekick_${VERSION}_${ARCH}.app.zip"

DMG="$(find "$BUNDLE/dmg" -maxdepth 1 -name '*.dmg' 2>/dev/null | head -n 1 || true)"
if [ -n "$DMG" ] && [ -f "$DMG" ]; then
  cp "$DMG" "$OUT/Sidekick_${VERSION}_${ARCH}.dmg"
  echo "Created $OUT/Sidekick_${VERSION}_${ARCH}.dmg"
else
  echo "No dmg found in $BUNDLE/dmg; skipped dmg."
fi

ls -lh "$OUT"
