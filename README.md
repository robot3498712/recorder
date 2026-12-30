# Recorder

Windows is the established version. **Linux and macOS are experimental.** Both are built and tested automatically on GitHub's machines, with real recordings on X11 and macOS. Nobody has tried them on a physical desktop yet. Wayland, microphones, HiDPI and Retina displays, several monitors and hardware encoders on Linux are untested.

## Windows

Build on Windows 11 with the Rust x86_64 MSVC toolchain, Visual Studio C++ Build Tools and Windows SDK (including rc.exe).

```powershell
cargo build --release
cargo clippy --all-targets
cargo test --release
```

Run `target\release\recorder.exe`. The exe includes its icon and static CRT. It uses Windows Graphics Capture, D3D11, Media Foundation and WASAPI. No Java or FFmpeg installation is needed to record.

## Controls

Click the red dot or press **Ctrl+Shift+F9** to start or stop. Closing the recorder saves the current recording. Click the underlined folder to open it. Use the triangle while idle to change options. About shows if the shortcut is unavailable. Linux and macOS expand the bar to show the options. Select an item, press Esc or click away to collapse it.

Entire Screen follows the window's monitor. In Custom Area, drag outside the box to draw, inside to move, or along an edge or corner to resize. Enter or Close accepts, Esc cancels. Coordinates are physical desktop pixels. Selection is clipped to one monitor and odd dimensions round down for NV12.

Defaults are 30 fps, High, yellow cursor and no audio. UI recordings use local time, for example `ScreenRecording 2026-01-01 at 12.30.45.mp4`, adding ` (1)` and so on for collisions. The default destination is Videos on Windows, the XDG Videos directory (or `~/Videos`) on Linux and `~/Movies` on macOS.

Settings live in `recorder.ini` beside the executable when writable. The fallback directories are `%APPDATA%\Recorder`, `$XDG_CONFIG_HOME/Recorder` (normally `~/.config/Recorder`) and `~/Library/Application Support/Recorder`. The Mac app bundle always uses Application Support.

Video targets H.264 High, 4:2:0 and limited-range BT.709. Windows quality levels are 90, 80 and 65 for Very High, High and Standard. Bitrate-based encoders use 32, 16 or 8 Mbit/s at 1080p30, scaled with pixel count and the square root of fps / 30. Audio targets 48 kHz stereo AAC at 192 kbit/s.

## Linux (experimental)

Use Rust stable and GStreamer 1.20 or newer. On Ubuntu 22.04 the build needs `pkg-config`, `libgstreamer1.0-dev`, `libgstreamer-plugins-base1.0-dev`, `libunwind-dev` and `libxkbcommon-x11-dev`. Build with `cargo build --release --locked` and run `target/release/recorder`.

Install the GStreamer base, good, bad and ugly plugin sets, `gstreamer1.0-x`, `gstreamer1.0-pulseaudio` and `gstreamer1.0-libav`. Use PulseAudio or PipeWire's PulseAudio server for system sound (default sink monitor) and microphone (default source). Install DejaVu Sans, `xdg-utils` and a desktop portal with a folder picker. The encoder probe tries NVIDIA, VA and Quick Sync before x264 (quality factors 16, 20 and 25) and OpenH264. OpenH264 may produce a lower profile.

- X11 uses `ximagesrc` and draws the selected cursor and click ring. Ctrl+Shift+F9 requires an available global shortcut.
- Wayland also needs `gstreamer1.0-pipewire`, PipeWire, `xdg-desktop-portal` and the compositor's ScreenCast backend. Select the monitor containing the bar for both area selection and capture. Coordinates are relative to the shared stream. The portal controls which screen is shared and may prompt again. Where supported, Recorder saves the restore token in `screencast-token` in the config directory. Delete that file to request a fresh selection.
- Wayland provides no global pointer or shortcut here. All visible cursor styles use the embedded system cursor without a click ring. No Cursor requests a hidden pointer. Use the record button.
- **Linux records the Recorder window** if it is in the captured region. Move it outside a custom area to keep it out of the picture.

## macOS 13 or later (experimental)

With Xcode command line tools, Rust stable and Python 3, run `cargo build --release --locked` once to populate the Cargo cache, then `bash ci/bundle-macos.sh`. The script builds offline for the host CPU, renders the icon from `src/shapes.rs`, creates `target/release/Recorder.app` and ad-hoc signs it as `io.github.robot3498712.recorder`. It does not notarize the app.

Enable Recorder under **System Settings → Privacy & Security → Screen Recording** (or **Screen & System Audio Recording**) and reopen it. Use the app bundle to request **Microphone** permission. A terminal invocation may need permission for the terminal itself. ScreenCaptureKit excludes Recorder and supplies the screen and system audio. Microphone capture uses AVCapture. AVAssetWriter uses the bitrate presets above for VideoToolbox H.264. The selector and recording use physical pixels on the current display. For the CLI use primary-display coordinates.

## Command line

```powershell
.\target\release\recorder.exe --record out.mp4 --seconds 5 --fps 60 --area 0,0,853,481 --quality very-high --audio system --cursor yellow | Out-Null
$LASTEXITCODE
Get-Content out.stats.txt
```

Use a new MP4 and stats filename for each run. Omit area for the primary monitor. Supported fps values are 60, 50, 30, 25, 20 and 10. Quality accepts very-high, high or standard. Audio accepts none, system, mic or both. Cursor accepts black, white, yellow or none. A nonzero exit indicates failure. Dropped counts missed capture deadlines. The encoder receives repeats for missed slots and unchanged frames to keep constant frame timing.

On Linux and macOS the same options work with the Unix executable. On Wayland the portal picks the display.

```sh
target/release/recorder --record out.mp4 --seconds 5 --fps 60 --area 0,0,853,481 --quality very-high --audio system --cursor yellow
cat out.stats.txt
```

## Verification and ports

`cargo test --release synthetic_mp4 -- --ignored --nocapture` uses temporary synthetic video, the local GPU, both encoder paths and `C:\Portable\ffmpeg\bin\ffprobe.exe`. The ignored window_smoke test opens and closes the UI. The separate ignored devices test briefly starts loopback and microphone without saving samples.

The shared CLI, settings, geometry, artwork and scheduling live in `src/cli.rs`, `src/model.rs`, `src/draw.rs`, `src/shapes.rs` and `src/engine.rs`. Windows adapters are in `src/platform/`. The Linux and Mac UI and media adapters are in `src/desktop/`.

After a release build, `bash ci/linux.sh` exercises Xvfb, Openbox, a dummy PulseAudio sink, CLI captures and the real UI. It needs the test packages listed in the workflow. `bash ci/macos-arm.sh` and `bash ci/macos-intel.sh` record through the CLI and by clicking the real UI. The Intel runner has no FFmpeg, so it skips the format checks. They post mouse clicks and capture the whole screen, so run them on a disposable machine only. The scripts write public test results to `out/`. These tests do not cover Wayland, a physical microphone, multiple displays or every hardware encoder.

## License

[GNU General Public License v3.0](LICENSE)
