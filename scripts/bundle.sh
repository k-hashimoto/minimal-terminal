#!/bin/bash
# Build a release binary and wrap it into MinimalTerminal.app
set -euo pipefail
cd "$(dirname "$0")/.."

NAME="MinimalTerminal"
APP="dist/$NAME.app"

cargo build --release

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/minimal-terminal "$APP/Contents/MacOS/$NAME"
# mt-edit must sit next to the app executable: the app puts that directory first in the
# PATH of its shells so `mt-edit` / $EDITOR work.
cp target/release/mt-edit "$APP/Contents/MacOS/mt-edit"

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
