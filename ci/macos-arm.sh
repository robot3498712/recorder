#!/usr/bin/env bash
set -euo pipefail
mkdir -p out
tmp=$(mktemp -d)
cleanup() {
  if [[ -n ${ui:-} ]]; then kill "$ui" 2>/dev/null || true; fi
  rm -rf "$tmp"
}
trap cleanup EXIT
cp target/release/recorder "$tmp/recorder"
# Never publish a desktop capture. Only the isolated Recorder window and stats may leave this runner.
skipped=false
if "$tmp/recorder" --record "$tmp/sample.mp4" --seconds 3 --fps 30 --area 0,0,641,361 --cursor none 2>"$tmp/error"; then
  test -s "$tmp/sample.mp4"
  grep -qx 'encoded=90' "$tmp/sample.stats.txt"
  cp "$tmp/sample.stats.txt" out/
  if command -v ffprobe >/dev/null; then
    python3 ci/probe.py "$tmp/sample.mp4" sample 640x360 30 3 none
  else
    echo 'ffprobe unavailable, checked file size and frame count only'
  fi
elif grep -q '^Screen Recording permission denied\.' "$tmp/error"; then
  skipped=true
  printf 'SKIPPED: %s\n' "$(cat "$tmp/error")" | tee out/screen-permission.txt
else
  cat "$tmp/error" >&2
  exit 1
fi

"$tmp/recorder" & ui=$!
# Window IDs are public even if TCC redacts titles. Match the PID, layer and bar size.
cat > "$tmp/window.swift" <<'SWIFT'
import CoreGraphics
import Foundation
let pid = Int(CommandLine.arguments[1])!
for _ in 0..<80 {
    let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String:Any]] ?? []
    for entry in list {
        guard entry["kCGWindowOwnerPID"] as? Int == pid,
              entry["kCGWindowLayer"] as? Int == 0,
              let b = entry["kCGWindowBounds"] as? [String:Any],
              let w = b["Width"] as? Int, let h = b["Height"] as? Int,
              (200...220).contains(w), (30...90).contains(h),
              let id = entry["kCGWindowNumber"] as? Int else { continue }
        print(id)
        exit(0)
    }
    Thread.sleep(forTimeInterval: 0.1)
}
exit(1)
SWIFT
id=$(swift "$tmp/window.swift" "$ui")
kill -0 "$ui"
if screencapture -x -o -l "$id" "$tmp/bar.png" 2>"$tmp/screenshot-error"; then
  test -s "$tmp/bar.png"
  cp "$tmp/bar.png" out/
elif $skipped && grep -Eiq 'could not create image|permission|not authorized|not permitted|cannot capture' "$tmp/screenshot-error"; then
  printf 'SKIPPED screenshot: %s\n' "$(cat "$tmp/screenshot-error")"
else
  cat "$tmp/screenshot-error" >&2
  exit 1
fi
kill -0 "$ui"
if $skipped; then echo 'SKIPPED Screen Recording (see screen-permission.txt)'; fi
