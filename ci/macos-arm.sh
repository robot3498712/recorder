#!/usr/bin/env bash
# Runs on a disposable CI Mac with an empty desktop, so its screen content may be published.
set -euo pipefail
mkdir -p out
tmp=$(mktemp -d)
cleanup() {
  for pid in ${ui:-} ${pattern:-}; do kill "$pid" 2>/dev/null || true; done
  rm -rf "$tmp"
}
trap cleanup EXIT
cp target/release/recorder "$tmp/recorder"
cat > "$tmp/ui.swift" <<'SWIFT'
import CoreGraphics
import Foundation
// ui.swift find PID -> "id x y w h"; ui.swift click X Y; ui.swift move X Y
let a = CommandLine.arguments
func post(_ t: CGEventType, _ p: CGPoint) {
    CGEvent(mouseEventSource: nil, mouseType: t, mouseCursorPosition: p, mouseButton: .left)!.post(tap: .cghidEventTap)
    Thread.sleep(forTimeInterval: 0.1)
}
if a[1] == "find" {
    let pid = Int(a[2])!
    for _ in 0..<80 {
        let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
        for e in list where e["kCGWindowOwnerPID"] as? Int == pid && e["kCGWindowLayer"] as? Int == 0 {
            let b = e["kCGWindowBounds"] as! [String: Any]
            let v = ["X", "Y", "Width", "Height"].map { b[$0] as! Int }
            print(e["kCGWindowNumber"] as! Int, v[0], v[1], v[2], v[3])
            exit(0)
        }
        Thread.sleep(forTimeInterval: 0.1)
    }
    exit(1)
}
let p = CGPoint(x: Double(a[2])!, y: Double(a[3])!)
post(.mouseMoved, p)
if a[1] == "click" { post(.leftMouseDown, p); post(.leftMouseUp, p) }
SWIFT
swiftc -O -o "$tmp/ui" "$tmp/ui.swift"
# Installing ffmpeg takes too long on Intel runners: check only the app itself there.
command -v ffprobe >/dev/null && media=true || media=false
limit() { if command -v timeout >/dev/null; then timeout 60 "$@"; else "$@"; fi; }
frame() { $media || return 0;  ffmpeg -nostdin -v error -y -ss 0.5 -i "$1" -frames:v 1 "out/$2.png"; }
fail=0
bad() { echo "FAIL: $*"; fail=1; }

if $media; then
ffmpeg -v error -y -f lavfi -i testsrc2=s=800x480:r=60:d=60 -f lavfi -i sine=f=997:r=48000:d=60 -c:v libx264 -preset veryfast -c:a aac "$tmp/pattern.mp4"
ffplay -v error -noborder -alwaysontop -left 100 -top 120 "$tmp/pattern.mp4" >"$tmp/pattern.log" 2>&1 & pattern=$!
sleep 3
fi
$media && { kill -0 "$pattern" || bad "test pattern did not start: $(cat "$tmp/pattern.log")"; }
"$tmp/ui" move 300 300
record() {
  local name=$1 size=$2 fps=$3 seconds=$4 audio=$5; shift 5
  if ! limit "$tmp/recorder" --record "$tmp/$name.mp4" --seconds "$seconds" --fps "$fps" "$@" 2>"$tmp/error"; then
    bad "$name: $(cat "$tmp/error")"; return
  fi
  cp "$tmp/$name.stats.txt" out/
  echo "$name: $(tr '\n' ' ' < "$tmp/$name.stats.txt")"
  frame "$tmp/$name.mp4" "$name"
  $media || return 0
  python3 ci/probe.py "$tmp/$name.mp4" "$name" "$size" "$fps" "$seconds" "$audio" 2>"$tmp/error" || bad "$name: $(tail -1 "$tmp/error")"
}
if $media; then native=$("$tmp/recorder" --record "$tmp/size.mp4" --seconds 1 --fps 10 && ffprobe -v error -show_entries stream=width,height -of csv=p=0:s=x "$tmp/size.mp4"); else native=unknown; fi
echo "display $native"
record full "$native" 60 4 none --cursor yellow --quality very-high
record area 852x480 30 3 none --area 101,121,853,481 --cursor white
record sound 640x360 30 3 tone --area 0,0,641,361 --cursor none --audio system

# The test video stays on top, so it would swallow the clicks below.
if $media; then kill "$pattern"; wait "$pattern" 2>/dev/null || true; pattern=; sleep 1; fi
mkdir "$tmp/movies"
printf 'folder=%s\n' "$tmp/movies" > "$tmp/recorder.ini"
"$tmp/recorder" 2>"$tmp/ui.log" & ui=$!
read -r id x y w h < <("$tmp/ui" find "$ui")
echo "window $w x $h at $x,$y"
title=$((h - 30))
screencapture -x -o -l "$id" out/bar.png
"$tmp/ui" click $((x + 192)) $((y + title + 15)); sleep 1
screencapture -x out/menu.png
"$tmp/ui" click $((x + 192)) $((y + title + 15)); sleep 1
"$tmp/ui" click $((x + 16)) $((y + title + 15)); sleep 4
screencapture -x out/recording.png
"$tmp/ui" click $((x + 16)) $((y + title + 15)); sleep 3
kill -0 "$ui" || bad "window closed: $(cat "$tmp/ui.log")"
file=$(ls "$tmp/movies"/*.mp4 2>/dev/null | head -1 || true)
if [[ -n $file ]]; then
  frame "$file" ui
  test -s "$file" || bad "ui: empty file"
  ! $media || python3 ci/probe.py "$file" ui "$native" 30 0 none 2>"$tmp/error" || bad "ui: $(tail -1 "$tmp/error")"
else
  bad "clicking the record button made no file: $(cat "$tmp/ui.log")"
fi
# Custom Area is the second menu row, 61 px below the top of the bar.
"$tmp/ui" click $((x + 192)) $((y + title + 15)); sleep 1
"$tmp/ui" click $((x + 70)) $((y + title + 61)); sleep 3
screencapture -x out/selector.png
kill -0 "$ui" || bad "area selector crashed: $(cat "$tmp/ui.log")"
[[ $fail == 0 ]] && echo PASS
exit $fail
