#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

PROFILE="release"
CARGO_FLAGS=(--release)
LAUNCH=1

for arg in "$@"; do
    case "$arg" in
        --dev)
            PROFILE="debug"
            CARGO_FLAGS=()
            ;;
        --no-launch)
            LAUNCH=0
            ;;
        -h|--help)
            echo "Usage: $0 [--dev] [--no-launch]"
            exit 0
            ;;
        *)
            echo "Unknown option: $arg" >&2
            exit 1
            ;;
    esac
done

VERSION="$(awk -F'"' '/^version[[:space:]]*=/{print $2; exit}' Cargo.toml)"
ICON_WORK_DIR="target/icon-build"
PNG_1024="$ICON_WORK_DIR/icon_1024.png"
ICONSET_DIR="$ICON_WORK_DIR/AppIcon.iconset"
ICNS_PATH="$ICON_WORK_DIR/AppIcon.icns"
APP_DIR="target/$PROFILE/Shadowing.app"
CONTENTS_DIR="$APP_DIR/Contents"
MACOS_DIR="$CONTENTS_DIR/MacOS"
RESOURCES_DIR="$CONTENTS_DIR/Resources"

echo "[1/4] Building shadowing-app ($PROFILE)..."
cargo build -p shadowing-app "${CARGO_FLAGS[@]}"

echo "[2/4] Generating AppIcon.icns..."
rm -rf "$ICON_WORK_DIR"
mkdir -p "$ICONSET_DIR"
cargo run -p shadowing-app --example export_icon -- "$PNG_1024"

sips -z 16 16     "$PNG_1024" --out "$ICONSET_DIR/icon_16x16.png"      >/dev/null
sips -z 32 32     "$PNG_1024" --out "$ICONSET_DIR/icon_16x16@2x.png"   >/dev/null
sips -z 32 32     "$PNG_1024" --out "$ICONSET_DIR/icon_32x32.png"      >/dev/null
sips -z 64 64     "$PNG_1024" --out "$ICONSET_DIR/icon_32x32@2x.png"   >/dev/null
sips -z 128 128   "$PNG_1024" --out "$ICONSET_DIR/icon_128x128.png"    >/dev/null
sips -z 256 256   "$PNG_1024" --out "$ICONSET_DIR/icon_128x128@2x.png" >/dev/null
sips -z 256 256   "$PNG_1024" --out "$ICONSET_DIR/icon_256x256.png"    >/dev/null
sips -z 512 512   "$PNG_1024" --out "$ICONSET_DIR/icon_256x256@2x.png" >/dev/null
sips -z 512 512   "$PNG_1024" --out "$ICONSET_DIR/icon_512x512.png"    >/dev/null
cp "$PNG_1024"    "$ICONSET_DIR/icon_512x512@2x.png"

iconutil -c icns "$ICONSET_DIR" -o "$ICNS_PATH"

echo "[3/4] Assembling and signing $APP_DIR (v$VERSION)..."
rm -rf "$APP_DIR"
mkdir -p "$MACOS_DIR" "$RESOURCES_DIR"
cp "target/$PROFILE/shadowing" "$MACOS_DIR/shadowing"
chmod +x "$MACOS_DIR/shadowing"
cp "$ICNS_PATH" "$RESOURCES_DIR/AppIcon.icns"

cat > "$CONTENTS_DIR/Info.plist" << PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>Shadowing</string>
    <key>CFBundleDisplayName</key>
    <string>Shadowing</string>
    <key>CFBundleIdentifier</key>
    <string>org.shadowing.Shadowing</string>
    <key>CFBundleVersion</key>
    <string>$VERSION</string>
    <key>CFBundleShortVersionString</key>
    <string>$VERSION</string>
    <key>CFBundleExecutable</key>
    <string>shadowing</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSMicrophoneUsageDescription</key>
    <string>Shadowing records your voice locally to compare intonation, rhythm, and pace against native speakers.</string>
</dict>
</plist>
PLIST

plutil -lint "$CONTENTS_DIR/Info.plist"
codesign --force --deep --sign - "$APP_DIR"
touch "$APP_DIR"

if [[ "$LAUNCH" -eq 1 ]]; then
    echo "[4/4] Restarting Shadowing.app..."
    pkill -f "$ROOT_DIR/target/.*/Shadowing.app/Contents/MacOS/shadowing" || true
    sleep 0.3
    open -n "$APP_DIR"
    echo "Launched $APP_DIR"
else
    echo "[4/4] Built $APP_DIR (--no-launch)."
fi
