#!/bin/bash
# Build dist/MinimalTerminal.app via scripts/bundle.sh, then copy it as minimal-terminal.app to:
#   - ~/Library/Mobile Documents/com~apple~CloudDocs/minimal-terminal/  (iCloud Drive; copied even if running)
#   - /Applications/                                                    (skipped with a warning if running / not writable)
# Usage: scripts/bundle-and-copy.sh
set -euo pipefail
cd "$(dirname "$0")/.."

SRC="dist/MinimalTerminal.app"
APP_NAME="minimal-terminal.app"
ICLOUD_DIR="$HOME/Library/Mobile Documents/com~apple~CloudDocs/minimal-terminal"
APPS_DIR="/Applications"

scripts/bundle.sh --no-install

copy_app() { # <dest dir>
  local dest="$1/$APP_NAME"
  rm -rf "$dest"
  ditto "$SRC" "$dest"
  xattr -dr com.apple.quarantine "$dest" || true
}

# iCloud Drive: running instances are fine to overwrite.
if mkdir -p "$ICLOUD_DIR" && copy_app "$ICLOUD_DIR"; then
  echo "Copied  $SRC -> $ICLOUD_DIR/$APP_NAME"
else
  echo "warning: failed to copy to $ICLOUD_DIR/$APP_NAME" >&2
fi

# /Applications: skip while the app is running or the directory isn't writable.
if pgrep -f "$APPS_DIR/($APP_NAME|MinimalTerminal.app)/Contents/MacOS/" >/dev/null 2>&1; then
  echo "warning: $APPS_DIR/$APP_NAME is running; skipped (quit it and re-run)" >&2
elif [ ! -w "$APPS_DIR" ]; then
  echo "warning: $APPS_DIR is not writable; skipped" >&2
elif copy_app "$APPS_DIR"; then
  echo "Copied  $SRC -> $APPS_DIR/$APP_NAME"
else
  echo "warning: failed to copy to $APPS_DIR/$APP_NAME; skipped" >&2
fi
