#!/usr/bin/env bash
set -Eeuo pipefail
trap 'echo "::error::Linux live test line $LINENO: $BASH_COMMAND"' ERR
mkdir -p out
tmp=$(mktemp -d)
export DISPLAY=:98 XDG_SESSION_TYPE=x11 XDG_RUNTIME_DIR="$tmp/runtime" HOME="$tmp/home"
unset WAYLAND_DISPLAY
mkdir -m 700 "$XDG_RUNTIME_DIR" "$HOME" "$tmp/movies"
cleanup() {
  if [[ $? != 0 ]]; then
    import -window root out/failure.png || true
    tail -n 20 "$tmp"/*.log || true
    ls -l "$tmp/movies" || true
    echo "::error::After ${SECONDS}s. Files: $(cd "$tmp" && ls -s *.mp4 movies 2>/dev/null | tr '\n' ' ') Stats: $(cat out/*.stats.txt 2>/dev/null | tr '\n' ' ')"
  fi
  for pid in ${ui:-} ${pattern:-} ${wm:-} ${xserver:-}; do kill "$pid" 2>/dev/null || true; done
  pulseaudio --kill 2>/dev/null || true
  rm -rf "$tmp"
}
trap cleanup EXIT
Xvfb "$DISPLAY" -screen 0 1280x800x24 -nolisten tcp >"$tmp/x.log" 2>&1 & xserver=$!
for i in {1..100}; do
  if xdotool getdisplaygeometry >/dev/null 2>&1; then break; fi
  sleep .1
done
kill -0 "$xserver"
[[ $(xdotool getdisplaygeometry) == '1280 800' ]]
openbox >"$tmp/wm.log" 2>&1 & wm=$!
pulseaudio --start --exit-idle-time=-1
pactl load-module module-null-sink sink_name=recorder rate=48000 channels=2 >/dev/null
pactl set-default-sink recorder
export PULSE_SINK=recorder
gst-launch-1.0 -q videotestsrc is-live=true pattern=ball ! video/x-raw,width=800,height=480,framerate=60/1 ! videoconvert ! ximagesink \
  audiotestsrc is-live=true freq=997 volume=0.35 ! audioconvert ! pulsesink >"$tmp/pattern.log" 2>&1 & pattern=$!
sleep 2
kill -0 "$wm" "$pattern"
pattern_window=$(xdotool getactivewindow)
xdotool mousemove 440 280
cp target/release/recorder "$tmp/recorder"
check() {
  python3 ci/probe.py "$@"
  ffmpeg -nostdin -v error -y -ss 0.3 -i "$1" -frames:v 1 "out/$2.png"
  test -s "out/$2.png"
}
record() {
  local name=$1 size=$2 fps=$3 seconds=$4 audio=$5
  shift 5
  timeout 60 "$tmp/recorder" --record "$tmp/$name.mp4" --seconds "$seconds" --fps "$fps" "$@"
  cp "$tmp/$name.stats.txt" out/
  grep -qx "encoded=$((seconds*fps))" "out/$name.stats.txt"
  check "$tmp/$name.mp4" "$name" "$size" "$fps" "$seconds" "$audio"
}
record full 1280x800 60 3 tone --audio system --cursor yellow
record area 852x480 30 3 tone --audio system --area 11,17,853,481 --cursor white --quality very-high
record black 1280x800 30 2 none --cursor black --quality standard
record none 1280x800 30 2 none --cursor none
kill -0 "$pattern"

printf 'folder=%s\n' "$tmp/movies" > "$tmp/recorder.ini"
"$tmp/recorder" & ui=$!
find_window() { timeout 12 xdotool search --onlyvisible --sync --name "^$1$" | head -n1; }
bar=$(find_window Recorder)
xdotool windowmove "$bar" 70 70 windowactivate --sync "$bar"
click() { xdotool mousemove --window "$bar" "$1" "$2" click 1; }
shot() {
  sleep .5
  import -window "$1" "out/$2.png"
  [[ $(identify -format '%wx%h' "out/$2.png") == "$3" ]]
  [[ $(identify -format '%k' "out/$2.png") -gt 10 ]]
}
shot "$bar" bar 206x30
click 192 15
xdotool mousemove --window "$bar" 70 61
shot "$bar" menu 206x513
click 70 61
selector=$(find_window 'Recording Area')
xdotool mousemove 40 40 mousedown 1 mousemove 890 520 mouseup 1
shot "$selector" selector 1280x800
xdotool key Escape
sleep .5
xdotool windowactivate --sync "$bar"
shopt -s nullglob
for mode in click hotkey close; do
  if [[ $mode == hotkey ]]; then
    xdotool windowactivate --sync "$pattern_window"
    xdotool key ctrl+shift+F9
  else
    click 16 15
  fi
  sleep 3
  files=("$tmp/movies"/ScreenRecording*.mp4)
  [[ ${#files[@]} == 1 ]]
  case $mode in
    click) click 16 15 ;;
    hotkey) xdotool key ctrl+shift+F9 ;;
    close) xdotool windowactivate --sync "$bar" key alt+F4 ;;
  esac
  for i in {1..150}; do
    if ffprobe -v quiet "${files[0]}"; then break; fi
    sleep .1
  done
  check "${files[0]}" "ui-$mode" 1280x800 30 0 none
  mv "${files[0]}" "$tmp/$mode.mp4"
  if [[ $mode != close ]]; then xdotool windowactivate --sync "$bar"; fi
done
timeout 15 tail --pid="$ui" -f /dev/null
wait "$ui"
ui=
kill -0 "$pattern"
