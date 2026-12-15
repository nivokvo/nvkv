#!/bin/bash
# build.sh ПРИЛОЖЕНИЕ: кладёт внутрь nvkv-browser.app. Сборка пропускается, если исходник не менялся.
set -e
H=$(cd "$(dirname "$0")" && pwd)
OUT="$H/../../../target/nvkv-browser"
[ "$OUT" -nt "$H/main.swift" ] || swiftc -O -swift-version 5 -o "$OUT" "$H/main.swift"
B="$1/Contents/Helpers/nvkv-browser.app/Contents"
rm -rf "$1/Contents/Helpers/nvkv-browser.app"; mkdir -p "$B/MacOS"
cp "$OUT" "$B/MacOS/nvkv-browser"
cat > "$B/Info.plist" <<'E'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>local.nvkv.browser</string>
<key>CFBundleName</key><string>nvkv browser</string>
<key>CFBundleExecutable</key><string>nvkv-browser</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>1</string>
<key>LSUIElement</key><true/>
<key>NSAppTransportSecurity</key><dict><key>NSAllowsArbitraryLoads</key><true/></dict>
</dict></plist>
E
