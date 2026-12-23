#!/usr/bin/env bash
# Builds dist/Rowbook.app for the processor of this Mac. The signature is local (ad hoc), so
# macOS asks for approval on other computers.
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
app=dist/Rowbook.app
export MACOSX_DEPLOYMENT_TARGET=12.0
cargo build --release --locked -p rowbook

mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" dist/icon.iconset
for size in 16 32 128 256 512; do
  for scale in 1 2; do
    pixels=$((size * scale))
    suffix=$([ "$scale" = 2 ] && echo "@2x" || true)
    # The full drawing has too much detail for 16 and 32 pixels.
    source=$([ "$pixels" -le 32 ] && echo assets/icon-small.png || echo assets/icon.png)
    sips -z $pixels $pixels "$source" \
      --out "dist/icon.iconset/icon_${size}x${size}${suffix}.png" >/dev/null
  done
done
iconutil -c icns dist/icon.iconset -o "$app/Contents/Resources/icon.icns"
cp "${CARGO_TARGET_DIR:-target}/release/rowbook" "$app/Contents/MacOS/rowbook"
cp LICENSE "$app/Contents/Resources/LICENSE"
python3 scripts/third-party-licenses.py >"$app/Contents/Resources/THIRD-PARTY-LICENSES.txt"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Rowbook</string>
  <key>CFBundleDisplayName</key><string>Rowbook</string>
  <key>CFBundleIdentifier</key><string>dev.rowbook.app</string>
  <key>CFBundleExecutable</key><string>rowbook</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --options runtime --sign - "$app"
codesign --verify --strict "$app"
echo "$app"
