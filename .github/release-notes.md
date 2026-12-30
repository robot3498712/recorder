Tiny screen recorder that saves straight to MP4: full screen or a custom area, 10 to 60 fps, with optional system sound and microphone.

| System | Download | Status |
|---|---|---|
| Windows 11 | `recorder-windows-x86_64.exe` | Ready to use, nothing to install |
| Linux | `recorder-linux-x86_64.tar.gz` | Experimental, needs GStreamer |
| macOS 13+, Apple Silicon | `Recorder-macos-apple-silicon.zip` | Experimental |
| macOS 13+, Intel | `Recorder-macos-intel.zip` | Experimental |

**Experimental** means it passed automated tests on virtual machines but has not been tried on a physical computer. Wayland, microphones on Linux and macOS, Retina displays and several monitors are untested.

- **Windows:** the exe is not signed, so SmartScreen may warn on first launch.
- **macOS:** the app is not notarized. If it is blocked, allow it under System Settings > Privacy & Security, and enable Screen Recording there too.
- **Linux:** built on Ubuntu 22.04. The README lists the GStreamer packages.

Click the red button or press Ctrl+Shift+F9 to start and stop.
