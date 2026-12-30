#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET=13.0
cargo build --offline --release --locked
app=target/release/Recorder.app
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$tmp/Recorder.iconset"
cp target/release/recorder "$app/Contents/MacOS/recorder"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>recorder</string>
  <key>CFBundleIdentifier</key><string>io.github.robot3498712.recorder</string>
  <key>CFBundleName</key><string>Recorder</string>
  <key>CFBundleDisplayName</key><string>Recorder</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleIconFile</key><string>Recorder.icns</string>
  <key>CFBundleShortVersionString</key><string>VERSION</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSMicrophoneUsageDescription</key><string>Include your microphone in screen recordings when you select microphone audio.</string>
</dict></plist>
PLIST
version=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
sed -i '' "s/VERSION/$version/" "$app/Contents/Info.plist"
cp LICENSE "$app/Contents/Resources/"
rustc --edition 2024 -O ci/icon.rs -o "$tmp/icon"
python3 - "$tmp" <<'PY'
from pathlib import Path
import struct, subprocess, sys, zlib
root = Path(sys.argv[1])
def chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag+data))
for n in (16,32,64,128,256,512,1024):
    pixels = subprocess.check_output([root/"icon", str(n)])
    assert len(pixels) == n*n*4
    rows = b"".join(b"\0"+pixels[i:i+n*4] for i in range(0,len(pixels),n*4))
    png = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR",struct.pack(">IIBBBBB",n,n,8,6,0,0,0))
           + chunk(b"IDAT",zlib.compress(rows)) + chunk(b"IEND",b""))
    for size, suffix in ((n,""),(n//2,"@2x")):
        if size in (16,32,128,256,512):
            (root/"Recorder.iconset"/f"icon_{size}x{size}{suffix}.png").write_bytes(png)
PY
iconutil -c icns "$tmp/Recorder.iconset" -o "$app/Contents/Resources/Recorder.icns"
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
echo "$app"
