# Recorder

Build on Windows 11 with the Rust x86_64 MSVC toolchain, Visual Studio C++ Build Tools and Windows SDK (including rc.exe).

```powershell
cargo build --release
cargo clippy --all-targets
cargo test --release
```

Run `target\release\recorder.exe`. The exe includes its icon and static CRT. It uses Windows Graphics Capture, D3D11, Media Foundation and WASAPI. No Java or FFmpeg installation is needed to record.

Click the red dot or press **Ctrl+Shift+F9** to start or stop. Closing the recorder saves the current recording. Click the underlined folder to open it. Use the triangle while idle to change options. About shows if the shortcut is unavailable.

Entire Screen follows the window's monitor. In Custom Area, drag outside the box to draw, inside to move, or along an edge or corner to resize. Enter or Close accepts, Esc cancels. Coordinates are physical desktop pixels. Selection is clipped to one monitor and odd dimensions round down for NV12.

Defaults are Videos, 30 fps, High, yellow cursor and no audio. Settings live in `recorder.ini` beside the executable or in `%APPDATA%\Recorder`. Video is H.264 High in quality-based mode (levels 90, 80 and 65 for Very High, High and Standard), so still screens give small files. Encoders without that mode fall back to 32, 16 or 8 Mbit/s at 1080p30, scaled with pixel count and the square root of fps / 30. Audio uses 48 kHz stereo AAC at a target of 192 kbit/s.

## Command line

```powershell
.\target\release\recorder.exe --record out.mp4 --seconds 5 --fps 60 --area 0,0,853,481 --quality very-high --audio system --cursor yellow | Out-Null
$LASTEXITCODE
Get-Content out.stats.txt
```

Use a new MP4 and stats filename for each run. Omit area for the primary monitor. Supported fps values are 60, 50, 30, 25, 20 and 10. Quality accepts very-high, high or standard. Audio accepts none, system, mic or both. Cursor accepts black, white, yellow or none. A nonzero exit indicates failure. Dropped counts missed capture deadlines. The encoder receives repeats for missed slots and unchanged frames to keep constant frame timing.

## Verification and ports

`cargo test --release synthetic_mp4 -- --ignored --nocapture` uses temporary synthetic video, the local GPU, both encoder paths and `C:\Portable\ffmpeg\bin\ffprobe.exe`. The ignored window_smoke test opens and closes the UI. The separate ignored devices test briefly starts loopback and microphone without saving samples.

Portable settings, state, geometry, drawing and scheduling are in `src/model.rs`, `src/draw.rs` and `src/engine.rs`. Windows adapters are under `src/platform/`. Add sibling macOS and Linux backends in `src/main.rs`, implementing Canvas, Media and native window, monitor, audio and exclusion support. Other systems currently exit with “not supported yet”.
