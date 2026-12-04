#!/bin/bash
# Build a release binary and wrap it into MinimalTerminal.app, then copy it to /Applications.
# Usage: scripts/bundle.sh [--no-install]   (or NO_INSTALL=1) to skip the /Applications copy.
set -euo pipefail
cd "$(dirname "$0")/.."

INSTALL=1
[ "${NO_INSTALL:-}" = "1" ] && INSTALL=0
for arg in "$@"; do
  case "$arg" in
    --no-install) INSTALL=0 ;;
    *) echo "error: unknown argument: $arg" >&2; exit 2 ;;
  esac
done

NAME="MinimalTerminal"
APP="dist/$NAME.app"

cargo build --release

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/minimal-terminal "$APP/Contents/MacOS/$NAME"
# mt-edit must sit next to the app executable: the app puts that directory first in the
# PATH of its shells so `mt-edit` / $EDITOR work.
cp target/release/mt-edit "$APP/Contents/MacOS/mt-edit"
# `minimal-terminal` on that same PATH, so the CLI (`bot send`, `config ...`) works in a pane under the
# name the skills use. The executable itself is called $NAME (the .app's CFBundleExecutable).
ln -s "$NAME" "$APP/Contents/MacOS/minimal-terminal"

# App icon: build AppIcon.icns from icon.png (macOS sips + iconutil only). Skipped with a
# warning when icon.png is missing.
ICON_SRC="icon.png"
ICON_PLIST=""
if [ -f "$ICON_SRC" ]; then
  TMP="$(mktemp -d)"
  trap 'rm -rf "$TMP"' EXIT
  ICONSET="$TMP/AppIcon.iconset"
  mkdir -p "$ICONSET"
  for size in 16 32 64 128 256 512; do
    sips -z "$size" "$size" "$ICON_SRC" --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
    sips -z "$((size * 2))" "$((size * 2))" "$ICON_SRC" --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
  done
  iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"
  ICON_PLIST="  <key>CFBundleIconFile</key><string>AppIcon</string>"
else
  echo "warning: $ICON_SRC not found; building without an app icon" >&2
fi

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundleDisplayName</key><string>$NAME</string>
  <key>CFBundleIdentifier</key><string>dev.local.minimal-terminal</string>
  <key>CFBundleExecutable</key><string>$NAME</string>
$ICON_PLIST
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>0.1.0</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

codesign --force --deep --sign - "$APP"
echo "Built $APP"

# Install into /Applications. Problems here only warn: the build above already succeeded.
if [ "$INSTALL" = "1" ]; then
  DEST="/Applications/$NAME.app"
  if pgrep -f "$DEST/Contents/MacOS/" >/dev/null 2>&1; then
    echo "warning: $DEST is running; skipping install (quit it and re-run)" >&2
  elif [ ! -w /Applications ]; then
    echo "warning: /Applications is not writable; skipping install" >&2
  elif rm -rf "$DEST" && ditto "$APP" "$DEST"; then
    xattr -dr com.apple.quarantine "$DEST" || true
    echo "Installed $DEST"
  else
    echo "warning: failed to copy to $DEST; skipping install" >&2
  fi
fi
