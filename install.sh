#!/bin/sh
# Sidekick one-command installer for macOS.
#
#   curl -fsSL https://raw.githubusercontent.com/landonring/sidekick/main/install.sh | sh
#
# What it does:
#   1. Finds the latest Sidekick release on GitHub.
#   2. Downloads the build for this Mac (Apple Silicon or Intel).
#   3. Removes the macOS quarantine flag (Sidekick is unsigned and open source).
#   4. Installs Sidekick.app to /Applications (or ~/Applications) and opens it.
#
# Optional environment variables:
#   SIDEKICK_REPO         GitHub repo (default: landonring/sidekick)
#   SIDEKICK_VERSION      Release tag to install (default: latest)
#   SIDEKICK_INSTALL_DIR  Where to put Sidekick.app (default: /Applications, else ~/Applications)

set -eu

REPO="${SIDEKICK_REPO:-landonring/sidekick}"
VERSION="${SIDEKICK_VERSION:-}"
APP_NAME="Sidekick"

say() {
  printf '%s\n' "$*"
}

fail() {
  printf 'Sidekick install failed: %s\n' "$*" >&2
  exit 1
}

# ---------- checks ----------

if [ "$(uname -s)" != "Darwin" ]; then
  fail "Sidekick runs on macOS only."
fi

for tool in curl unzip xattr open uname sed; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    fail "missing required tool: $tool"
  fi
done

# ---------- architecture ----------

case "$(uname -m)" in
  arm64|aarch64) ARCH="aarch64" ;;
  x86_64|amd64)  ARCH="x64" ;;
  *) fail "unsupported CPU architecture: $(uname -m)" ;;
esac

say "Sidekick installer"
say "  Repo:  $REPO"
say "  Arch:  $ARCH ($(uname -m))"

# ---------- release lookup ----------

if [ -n "$VERSION" ]; then
  API_URL="https://api.github.com/repos/$REPO/releases/tags/$VERSION"
else
  API_URL="https://api.github.com/repos/$REPO/releases/latest"
fi

say "  Looking up the release..."

RELEASE_JSON="$(curl -fsSL --max-time 30 "$API_URL" 2>/dev/null || true)"

if [ -z "$RELEASE_JSON" ]; then
  fail "could not reach GitHub ($API_URL).
There may be no release yet. You can build from source instead:
  git clone https://github.com/$REPO.git
  cd sidekick && see README.md (Build from source)"
fi

# Extract asset names and URLs from the GitHub JSON. No jq or python3 needed:
# flatten to one line, split between asset objects, then pull each "name" +
# "browser_download_url" pair. Output lines are "name|url".
ASSET_LINES="$(
  printf '%s' "$RELEASE_JSON" |
    tr -d '\n' |
    sed 's/},[[:space:]]*{/}\n{/g' |
    sed -n 's/.*"name":[[:space:]]*"\([^"]*\)".*"browser_download_url":[[:space:]]*"\([^"]*\)".*/\1|\2/p'
)"

if [ -z "$ASSET_LINES" ]; then
  # The release exists but has no assets, or the tag is not found.
  if printf '%s' "$RELEASE_JSON" | awk '/"message":/ { print }' | awk '/Not Found|No releases/ { found=1 } END { exit !found }'; then
    fail "no release found for $REPO. Build from source instead (see README.md)."
  fi
  fail "the release has no downloadable files yet. Build from source instead (see README.md)."
fi

# Pick the best asset for this architecture:
#   1. *_<arch>.app.zip     (preferred: one file, easy to unzip)
#   2. *_<arch>.zip
#   3. *.dmg  (universal or matching arch)
ASSET_NAME=""
ASSET_URL=""

for want in "_${ARCH}.app.zip" "_${ARCH}.zip"; do
  [ -n "$ASSET_NAME" ] && break
  while IFS='|' read -r n u; do
    case "$n" in
      *"$want")
        ASSET_NAME="$n"
        ASSET_URL="$u"
        break
        ;;
    esac
  done <<EOF
$ASSET_LINES
EOF
done

if [ -z "$ASSET_NAME" ]; then
  while IFS='|' read -r n u; do
    case "$n" in
      *_"${ARCH}.dmg"|Sidekick.dmg|Sidekick_*.dmg)
        ASSET_NAME="$n"
        ASSET_URL="$u"
        break
        ;;
    esac
  done <<EOF
$ASSET_LINES
EOF
fi

if [ -z "$ASSET_NAME" ]; then
  say "Available release files:"
  while IFS='|' read -r n u; do
    say "  - $n"
  done <<EOF
$ASSET_LINES
EOF
  fail "no release file found for this Mac ($ARCH). Build from source instead (see README.md)."
fi

say "  File:  $ASSET_NAME"

# ---------- download ----------

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/sidekick-install.XXXXXX")"
cleanup() {
  if [ -n "${MOUNT_DIR:-}" ] && [ -d "${MOUNT_DIR:-}" ]; then
    hdiutil detach "$MOUNT_DIR" >/dev/null 2>&1 || true
  fi
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT HUP INT TERM

DOWN_FILE="$TMP_DIR/$ASSET_NAME"
say "  Downloading..."
if ! curl -fL --retry 3 --retry-delay 2 --connect-timeout 20 -o "$DOWN_FILE" "$ASSET_URL"; then
  fail "download failed. Check your network connection and try again."
fi

# ---------- unpack ----------

case "$ASSET_NAME" in
  *.zip)
    mkdir -p "$TMP_DIR/unpacked"
    if ! unzip -q -o "$DOWN_FILE" -d "$TMP_DIR/unpacked"; then
      fail "could not unzip $ASSET_NAME"
    fi
    FOUND_APP="$(find "$TMP_DIR/unpacked" -maxdepth 3 -name "$APP_NAME.app" -type d 2>/dev/null | head -n 1)"
    ;;
  *.dmg)
    MOUNT_DIR="$TMP_DIR/mnt"
    mkdir -p "$MOUNT_DIR"
    if ! hdiutil attach -nobrowse -noautoopen -readonly -mountpoint "$MOUNT_DIR" "$DOWN_FILE" >/dev/null 2>&1; then
      fail "could not open $ASSET_NAME"
    fi
    FOUND_APP="$MOUNT_DIR/$APP_NAME.app"
    if [ ! -d "$FOUND_APP" ]; then
      FOUND_APP="$(find "$MOUNT_DIR" -maxdepth 2 -name "$APP_NAME.app" -type d 2>/dev/null | head -n 1)"
    fi
    ;;
  *)
    fail "don't know how to open $ASSET_NAME"
    ;;
esac

if [ -z "${FOUND_APP:-}" ] || [ ! -d "$FOUND_APP" ]; then
  fail "the download did not contain $APP_NAME.app"
fi

# ---------- install ----------

INSTALL_DIR="${SIDEKICK_INSTALL_DIR:-/Applications}"
if [ -z "${SIDEKICK_INSTALL_DIR:-}" ] && [ ! -w "$INSTALL_DIR" ]; then
  INSTALL_DIR="$HOME/Applications"
  say "  /Applications is not writable. Installing to $INSTALL_DIR instead."
fi
mkdir -p "$INSTALL_DIR" 2>/dev/null || fail "could not create $INSTALL_DIR"
if [ ! -w "$INSTALL_DIR" ]; then
  fail "$INSTALL_DIR is not writable. Set SIDEKICK_INSTALL_DIR to a folder you can write to."
fi

DEST_APP="$INSTALL_DIR/$APP_NAME.app"

# Quit a running copy first.
if [ -d "$DEST_APP" ]; then
  osascript -e "tell application \"$APP_NAME\" to quit" >/dev/null 2>&1 || true
  sleep 1
fi

say "  Installing to $DEST_APP..."
rm -rf "$DEST_APP"
if ! cp -R "$FOUND_APP" "$DEST_APP"; then
  fail "could not copy Sidekick.app to $INSTALL_DIR. Set SIDEKICK_INSTALL_DIR to a folder you can write to."
fi

# Sidekick is unsigned (no Apple Developer account). Remove the quarantine flag
# so Gatekeeper does not block it. The source code is public and MIT licensed.
xattr -dr com.apple.quarantine "$DEST_APP" >/dev/null 2>&1 || true

# ---------- open ----------

open "$DEST_APP" >/dev/null 2>&1 || true

say ""
say "Sidekick is installed at $DEST_APP"
say "It is open now. On first launch, allow Accessibility and Screen Recording when Sidekick asks."
say "Sidekick is unsigned, so macOS may show a security message. It is safe: the code is open source (MIT)."
say ""
say "To update later, use the Update button in the app."
