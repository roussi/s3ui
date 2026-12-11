#!/bin/sh
set -eu

cd "$(dirname "$0")/.."
profile=${1:-release}
cargo=${CARGO:-cargo}
case "$profile" in
  release) "$cargo" build --locked --release ;;
  debug) "$cargo" build --locked ;;
  *) printf 'Usage: %s [release|debug]\n' "$0" >&2; exit 2 ;;
esac
target_dir=${CARGO_TARGET_DIR:-target}
bundle="$target_dir/$profile/S3UI.app"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
install -m 755 "$target_dir/$profile/s3ui" "$bundle/Contents/MacOS/s3ui"
install -m 644 assets/S3UI.icns "$bundle/Contents/Resources/S3UI.icns"
cat > "$bundle/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key><string>s3ui</string>
    <key>CFBundleIdentifier</key><string>com.aroussi.s3ui</string>
    <key>CFBundleName</key><string>S3UI</string>
    <key>CFBundleDisplayName</key><string>S3UI</string>
    <key>CFBundleIconFile</key><string>S3UI.icns</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>0.1.0</string>
    <key>CFBundleVersion</key><string>1</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
codesign --force --sign - "$bundle"
printf '%s\n' "$bundle"
