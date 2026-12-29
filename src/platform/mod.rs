mod audio;
mod gpu;
mod sink;
mod ui;
use crate::engine::{self, Media, Res};
use crate::model::*;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, mpsc::Sender},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::*, Graphics::Gdi::*, Media::MediaFoundation::*, System::WinRT::*, UI::HiDpi::*,
};
struct Pipeline<'a> {
    gpu: &'a gpu::Gpu,
    writer: sink::Sink,
    sound: audio::Mixer,
    last: windows::Win32::Graphics::Direct3D11::ID3D11Texture2D,
    cursor: Option<(i32, i32, bool)>,
}
impl Media for Pipeline<'_> {
    fn start_audio(&mut self) -> Res<()> {
        self.sound.start()
    }
    fn update(&mut self) -> Res<(u64, bool)> {
        let n = self.gpu.grab()?;
        let cursor = self.gpu.cursor();
        let changed = n > 0 || cursor != self.cursor;
        if changed {
            self.last = self.gpu.convert(cursor)?;
            self.cursor = cursor
        }
        Ok((n, changed))
    }
    fn encode(&mut self, from: i64, to: i64) -> Res<()> {
        Ok(self.writer.frame(&self.last, from, to)?)
    }
    fn audio_until(&mut self, frames: u64, finish: bool) -> Res<()> {
        self.sound.pump(&self.writer, frames, finish)
    }
}
fn monitors() -> Vec<(HMONITOR, Area)> {
    unsafe extern "system" fn add(
        m: HMONITOR,
        _: HDC,
        r: *mut RECT,
        p: LPARAM,
    ) -> windows::core::BOOL {
        unsafe {
            let r = *r;
            (*(p.0 as *mut Vec<(HMONITOR, Area)>)).push((
                m,
                Area::new(r.left, r.top, r.right - r.left, r.bottom - r.top),
            ));
            true.into()
        }
    }
    let mut list = vec![];
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(add), LPARAM(&mut list as *mut _ as _));
    }
    list
}
fn resolve(a: Area) -> Option<(HMONITOR, Area, Area)> {
    monitors()
        .into_iter()
        .filter_map(|(m, b)| Some((m, b, a.clip(b)?)))
        .max_by_key(|(_, _, a)| a.w as i64 * a.h as i64)
}
fn screen(hwnd: HWND) -> Res<Area> {
    let m = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY) };
    Ok(monitors()
        .into_iter()
        .find(|(h, _)| *h == m)
        .ok_or("No display available")?
        .1)
}
struct Runtime;
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            RoUninitialize()
        }
    }
}
fn record(
    path: &Path,
    s: &Settings,
    area: Area,
    seconds: Option<u32>,
    stop: &AtomicBool,
    ready: Option<Sender<Instant>>,
) -> Res<String> {
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED)?;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?
    }
    let _rt = Runtime;
    let (m, b, a) = resolve(area).ok_or("Recording area is outside all displays")?;
    let a = a.even();
    let sound = audio::Mixer::new(s.audio)?;
    let gpu = gpu::Gpu::new(m, b, a, s)
        .map_err(|e| format!("Windows Graphics Capture / D3D11 initialization: {e}"))?;
    let open = |hw| sink::Sink::new(path, s, a, &gpu.dev, hw);
    let mut writer = open(true).or_else(|hw| {
        open(false)
            .map_err(|sw| format!("Encoder initialization failed. Hardware: {hw}. Software: {sw}"))
    })?;
    let wait = Instant::now();
    let initial = loop {
        let n = gpu.grab()?;
        if n > 0 {
            break n;
        }
        if wait.elapsed() > Duration::from_secs(5) {
            return Err("No screen frames arrived within five seconds".into());
        }
        thread::sleep(Duration::from_millis(2))
    };
    let cursor = gpu.cursor();
    let last = gpu.convert(cursor)?;
    let fps = s.fps;
    if let Err(hw) = writer.frame(&last, 0, ticks(1, fps)) {
        drop(writer);
        writer = open(false)
            .map_err(|sw| format!("First video sample: {hw}. Software fallback: {sw}"))?;
        writer.frame(&last, 0, ticks(1, fps))?
    }
    let mut pipe = Pipeline {
        gpu: &gpu,
        writer,
        sound,
        last,
        cursor,
    };
    let result = engine::pace(&mut pipe, fps, seconds, stop, ready);
    let finalized = pipe.writer.finish();
    let engine::Stats {
        captured,
        encoded,
        repeated,
        dropped,
    } = result?;
    finalized.map_err(|e| format!("Finalizing MP4: {e}"))?;
    Ok(format!(
        "captured={}\nencoded={encoded}\nrepeated={repeated}\ndropped={dropped}\nencoder={}\n",
        initial + captured,
        pipe.writer.encoder
    ))
}
pub fn run() -> Res<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let mut args = std::env::args().skip(1);
    let Some(first) = args.next() else {
        return ui::run();
    };
    if first != "--record" {
        return Err("Expected --record out.mp4 --seconds N".into());
    }
    let path = std::path::absolute(args.next().ok_or("Missing output filename")?)?;
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
    {
        return Err("The output filename must end with .mp4".into());
    }
    let mut s = Settings::new(PathBuf::new());
    let mut seconds = None;
    while let Some(k) = args.next() {
        let v = args.next().ok_or("Missing option value")?;
        if k == "--seconds" {
            seconds = Some(v.parse::<u32>()?)
        } else if !matches!(
            k.as_str(),
            "--area" | "--fps" | "--quality" | "--audio" | "--cursor"
        ) || s.set(&k[2..], &v).is_none()
        {
            return Err(format!("Invalid option {k} {v}").into());
        }
    }
    let seconds = seconds
        .filter(|n| *n > 0)
        .ok_or("Expected --seconds N greater than zero")?;
    let a = match s.area {
        Some(a) => a,
        None => screen(HWND::default())?,
    };
    let stats = path.with_extension("stats.txt");
    fs::File::create_new(&path)?;
    let mut report_file = fs::File::create_new(&stats).inspect_err(|_| {
        let _ = fs::remove_file(&path);
    })?;
    use std::io::Write;
    match record(&path, &s, a, Some(seconds), &AtomicBool::new(false), None) {
        Ok(report) => {
            report_file.write_all(report.as_bytes())?;
            Ok(())
        }
        Err(e) => {
            let _ = fs::remove_file(&path);
            let _ = writeln!(report_file, "error={e}");
            Err(e)
        }
    }
}
mod menu;
mod paint;
#[cfg(test)]
mod verify;
