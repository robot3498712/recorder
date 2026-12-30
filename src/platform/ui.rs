use super::paint::Surface;
use super::*;
use crate::draw;
use std::{
    cell::RefCell,
    sync::{
        Arc,
        mpsc::{self, Receiver},
    },
};
use windows::Win32::System::{LibraryLoader::GetModuleHandleW, SystemInformation::GetLocalTime};
pub(super) use windows::{
    Win32::{
        System::Com::*,
        UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, PWSTR, w},
};
const CLASS: windows::core::PCWSTR = w!("RustRecorder");
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0);
pub fn take_path(p: PWSTR) -> Res<PathBuf> {
    unsafe {
        let path = p.to_string();
        CoTaskMemFree(Some(p.0.cast()));
        Ok(path?.into())
    }
}
fn known(id: &windows::core::GUID) -> Res<PathBuf> {
    unsafe { take_path(SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)?) }
}
fn settings() -> Res<(Settings, PathBuf)> {
    let videos = known(&FOLDERID_Videos)?;
    let mut path = std::env::current_exe()?.with_file_name("recorder.ini");
    if fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&path)
        .is_err()
    {
        let dir = known(&FOLDERID_RoamingAppData)?.join("Recorder");
        fs::create_dir_all(&dir)?;
        path = dir.join("recorder.ini")
    }
    let mut s = Settings::read(videos, &fs::read_to_string(&path).unwrap_or_default());
    s.area = s.area.and_then(resolve).map(|(_, _, a)| a);
    s.custom &= s.area.is_some();
    Ok((s, path))
}
fn message(hwnd: HWND, msg: &str, error: bool) {
    unsafe {
        MessageBoxW(
            (!hwnd.is_invalid()).then_some(hwnd),
            &HSTRING::from(msg),
            w!("Recorder"),
            MB_OK
                | if error {
                    MB_ICONERROR
                } else {
                    MB_ICONINFORMATION
                },
        );
    }
}
fn redraw(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}
struct Selector {
    hwnd: HWND,
    background: Surface,
    bounds: Area,
    monitor: Area,
    area: Area,
    drag: Option<(Area, u8, (i32, i32))>,
}
impl Selector {
    fn new(owner: HWND, s: &Settings) -> Res<Self> {
        unsafe {
            let b = Area::new(
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            );
            let background = Surface::snapshot(b)?;
            let m = screen(owner)?;
            let (_, monitor, area) = s.area.and_then(resolve).unwrap_or((
                HMONITOR::default(),
                m,
                Area::new(m.x + m.w / 8, m.y + m.h / 8, m.w * 3 / 4, m.h * 3 / 4),
            ));
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                CLASS,
                w!("Recording Area"),
                WS_POPUP,
                b.x,
                b.y,
                b.w,
                b.h,
                Some(owner),
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            Ok(Self {
                hwnd,
                background,
                bounds: b,
                monitor,
                area,
                drag: None,
            })
        }
    }
    fn event(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> Res<Option<bool>> {
        unsafe {
            let (x, y) = (
                self.bounds.x + l.0 as i16 as i32,
                self.bounds.y + (l.0 >> 16) as i16 as i32,
            );
            let close = draw::close_rect(self.area, self.monitor).has(x, y);
            match msg {
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = BeginPaint(self.hwnd, &mut ps);
                    let surface = Surface::new(dc, self.bounds, 1.);
                    self.background.show(surface.dc);
                    draw::overlay(&surface, self.area, self.monitor);
                    surface.show(dc);
                    let _ = EndPaint(self.hwnd, &ps);
                }
                WM_KEYDOWN if w.0 == VK_RETURN.0 as usize => return Ok(Some(true)),
                WM_CLOSE => return Ok(Some(false)),
                WM_KEYDOWN if w.0 == VK_ESCAPE.0 as usize => return Ok(Some(false)),
                WM_LBUTTONDOWN => {
                    if close {
                        return Ok(Some(true));
                    }
                    let mode = self.area.hit(x, y);
                    if mode == 0 {
                        let Some((_, m)) = monitors().into_iter().find(|(_, a)| a.has(x, y)) else {
                            return Ok(None);
                        };
                        self.monitor = m;
                    }
                    self.drag = Some((self.area, mode, (x, y)));
                    SetCapture(self.hwnd);
                }
                WM_MOUSEMOVE => {
                    let mode = if let Some((a, mode, start)) = self.drag {
                        self.area = a.drag(self.monitor, mode, start, (x, y));
                        redraw(self.hwnd);
                        mode
                    } else {
                        self.area.hit(x, y)
                    };
                    let cursor = if close && self.drag.is_none() {
                        IDC_HAND
                    } else {
                        match mode {
                            1 | 2 => IDC_SIZEWE,
                            4 | 8 => IDC_SIZENS,
                            5 | 10 => IDC_SIZENWSE,
                            6 | 9 => IDC_SIZENESW,
                            16 => IDC_SIZEALL,
                            _ => IDC_CROSS,
                        }
                    };
                    SetCursor(Some(LoadCursorW(None, cursor)?));
                }
                WM_LBUTTONUP => {
                    self.drag = None;
                    let _ = ReleaseCapture();
                }
                WM_CAPTURECHANGED => self.drag = None,
                _ => {}
            }
            Ok(None)
        }
    }
}
struct Job {
    stop: Arc<AtomicBool>,
    ready: Receiver<Instant>,
    done: Receiver<Result<String, String>>,
}
struct App {
    hwnd: HWND,
    s: Settings,
    path: PathBuf,
    hotkey: bool,
    selector: Option<Selector>,
    state: State,
    job: Option<Job>,
    start: Instant,
    closing: bool,
    link: i32,
}
impl App {
    fn toggle(&mut self) -> Res<()> {
        if let Some(job) = &self.job {
            job.stop.store(true, Ordering::Relaxed);
            self.state.toggle();
            return Ok(());
        }
        unsafe {
            SetWindowDisplayAffinity(self.hwnd, WDA_EXCLUDEFROMCAPTURE)
                .map_err(|e| format!("Cannot exclude Recorder from capture: {e}"))?
        }
        let mut a = screen(self.hwnd)?;
        if self.s.custom {
            if let Some((_, _, area)) = self.s.area.and_then(resolve) {
                a = area
            } else {
                self.s.custom = false;
                self.s.area = None;
                fs::write(&self.path, self.s.ini())?
            }
        }
        let (tx, ready) = mpsc::channel();
        let (send, done) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let s = self.s.clone();
        thread::Builder::new()
            .name("record".into())
            .spawn(move || {
                let result = (|| -> Res<String> {
                    let t = unsafe { GetLocalTime() };
                    let stamp = format!(
                        "{:04}-{:02}-{:02} at {:02}.{:02}.{:02}",
                        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
                    );
                    fs::create_dir_all(&s.folder)?;
                    let path = reserve(&s.folder, &stamp)?;
                    let r = record(&path, &s, a, None, &cancel, Some(tx));
                    if r.is_err() && fs::metadata(&path).is_ok_and(|m| m.len() == 0) {
                        let _ = fs::remove_file(path);
                    }
                    r
                })();
                let _ = send.send(result.map_err(|e| e.to_string()));
            })?;
        self.state.toggle();
        self.job = Some(Job { stop, ready, done });
        Ok(())
    }
    fn poll(&mut self) {
        let Some(job) = &self.job else { return };
        if self.state == State::Starting
            && let Ok(t) = job.ready.try_recv()
        {
            self.start = t;
            self.state = State::Recording
        }
        let result = match job.done.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => {
                redraw(self.hwnd);
                return;
            }
            Err(_) => Err("Recording thread stopped unexpectedly".into()),
        };
        self.job = None;
        self.state = State::Idle;
        // Hidden only while recording, so ordinary screenshots still show the window.
        unsafe {
            let _ = SetWindowDisplayAffinity(self.hwnd, WDA_NONE);
        }
        if let Err(e) = result {
            message(self.hwnd, &e, true)
        }
        if self.closing {
            unsafe { PostQuitMessage(0) }
        }
        redraw(self.hwnd)
    }
    fn options(&mut self) -> Res<()> {
        let id = menu::popup(self.hwnd, &self.s)?;
        match id {
            1 => self.s.custom = false,
            2 => {
                self.selector = Some(Selector::new(self.hwnd, &self.s)?);
                return Ok(());
            }
            10..=15 => self.s.fps = FPS[id - 10],
            20..=22 => self.s.quality = id - 20,
            30..=33 => self.s.audio = id - 30,
            40..=43 => self.s.cursor = id - 40,
            50 => {
                if let Some(p) = menu::folder(self.hwnd, &self.s.folder)? {
                    self.s.folder = p
                }
            }
            51 => {
                message(
                    self.hwnd,
                    if self.hotkey {
                        concat!(
                            "Recorder ",
                            env!("CARGO_PKG_VERSION"),
                            "\nH.264 / MP4\nCtrl+Shift+F9 starts or stops recording."
                        )
                    } else {
                        concat!(
                            "Recorder ",
                            env!("CARGO_PKG_VERSION"),
                            "\nCtrl+Shift+F9 is unavailable. Use the record button."
                        )
                    },
                    false,
                );
                return Ok(());
            }
            _ => return Ok(()),
        }
        fs::write(&self.path, self.s.ini())?;
        Ok(())
    }
    fn event(&mut self, h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Res<()> {
        unsafe {
            if let Some(sel) = &mut self.selector {
                if sel.hwnd == h {
                    if let Some(accept) = sel.event(msg, w, l)? {
                        let area = sel.area;
                        DestroyWindow(sel.hwnd)?;
                        self.selector = None;
                        if accept {
                            self.s.area = Some(area);
                            self.s.custom = true;
                            fs::write(&self.path, self.s.ini())?
                        }
                        redraw(self.hwnd)
                    }
                    return Ok(());
                }
                if msg != WM_PAINT {
                    return Ok(());
                }
            }
            if h != self.hwnd {
                return Ok(());
            }
            let scale = GetDpiForWindow(h) as f32 / 96.;
            let x = (l.0 as i16 as f32 / scale) as i32;
            match msg {
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = BeginPaint(h, &mut ps);
                    let mut r = RECT::default();
                    GetClientRect(h, &mut r)?;
                    let c = Surface::new(dc, Area::new(0, 0, r.right, r.bottom), scale);
                    let name = self
                        .s
                        .folder
                        .file_name()
                        .unwrap_or(self.s.folder.as_os_str())
                        .to_string_lossy();
                    self.link = draw::bar(&c, self.state, self.start.elapsed().as_secs(), &name);
                    c.show(dc);
                    let _ = EndPaint(h, &ps);
                }
                WM_TIMER => self.poll(),
                WM_DPICHANGED => {
                    let r = *(l.0 as *const RECT);
                    resize(h, r.left, r.top, w.0 as u16 as u32)?;
                }
                WM_MOUSEMOVE => {
                    let over = x < 30
                        || (self.link..180).contains(&x)
                        || (x >= 180 && self.state == State::Idle);
                    SetCursor(Some(LoadCursorW(
                        None,
                        if over { IDC_HAND } else { IDC_ARROW },
                    )?));
                }
                WM_HOTKEY => {
                    self.toggle()?;
                    redraw(h)
                }
                WM_LBUTTONDOWN => {
                    if x < 30 {
                        self.toggle()?
                    } else if (self.link..180).contains(&x) {
                        fs::create_dir_all(&self.s.folder)?;
                        if ShellExecuteW(
                            Some(h),
                            w!("open"),
                            &HSTRING::from(self.s.folder.as_os_str()),
                            None,
                            None,
                            SW_SHOWNORMAL,
                        )
                        .0 as usize
                            <= 32
                        {
                            return Err("Cannot open output folder".into());
                        }
                    } else if x >= 180 && self.state == State::Idle {
                        self.options()?
                    }
                    redraw(h)
                }
                WM_CLOSE => {
                    if self.job.is_some() {
                        self.closing = true;
                        self.toggle()?
                    } else {
                        PostQuitMessage(0)
                    }
                }
                _ => {}
            }
            Ok(())
        }
    }
}
thread_local! {static APP:RefCell<Option<App>>=const{RefCell::new(None)};}
extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if matches!(
            msg,
            WM_PAINT
                | WM_TIMER
                | WM_DPICHANGED
                | WM_MOUSEMOVE
                | WM_HOTKEY
                | WM_LBUTTONDOWN
                | WM_LBUTTONUP
                | WM_CLOSE
                | WM_KEYDOWN
                | WM_CAPTURECHANGED
        ) {
            let handled = APP.with(|cell| {
                let Ok(mut slot) = cell.try_borrow_mut() else {
                    return false;
                };
                let Some(a) = slot.as_mut() else { return false };
                if let Err(e) = a.event(h, msg, w, l) {
                    message(h, &e.to_string(), true)
                }
                true
            });
            if handled {
                return LRESULT(0);
            }
        }
        DefWindowProcW(h, msg, w, l)
    }
}
fn resize(h: HWND, x: i32, y: i32, dpi: u32) -> Res<()> {
    unsafe {
        let mut r = RECT {
            right: ((206 * dpi + 48) / 96) as _,
            bottom: ((30 * dpi + 48) / 96) as _,
            ..Default::default()
        };
        AdjustWindowRectExForDpi(&mut r, STYLE, false, WINDOW_EX_STYLE::default(), dpi)?;
        SetWindowPos(
            h,
            None,
            x,
            y,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )?;
        Ok(())
    }
}
fn icon(instance: HINSTANCE, metric: SYSTEM_METRICS_INDEX) -> Res<HICON> {
    unsafe {
        let side = GetSystemMetrics(metric);
        let name = windows::core::PCWSTR(1 as _);
        let handle = LoadImageW(Some(instance), name, IMAGE_ICON, side, side, LR_SHARED)?;
        Ok(HICON(handle.0))
    }
}
pub fn run() -> Res<()> {
    let r = launch();
    if let Err(e) = &r {
        message(HWND::default(), &e.to_string(), true)
    }
    r
}
fn launch() -> Res<()> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let (s, path) = if cfg!(test) {
            (Settings::new(known(&FOLDERID_Videos)?), PathBuf::new())
        } else {
            settings()?
        };
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as _,
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: CLASS,
            hIcon: icon(instance, SM_CXICON)?,
            hIconSm: icon(instance, SM_CXSMICON)?,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err(windows::core::Error::from_thread().into());
        }
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS,
            w!("Recorder"),
            STYLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            222,
            70,
            None,
            None,
            Some(instance),
            None,
        )?;
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r)?;
        resize(hwnd, r.left, r.top, GetDpiForWindow(hwnd))?;
        let hotkey = RegisterHotKey(
            Some(hwnd),
            1,
            MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
            VK_F9.0 as _,
        )
        .is_ok();
        APP.with(|a| {
            *a.borrow_mut() = Some(App {
                hwnd,
                s,
                path,
                hotkey,
                selector: None,
                state: State::Idle,
                job: None,
                start: Instant::now(),
                closing: false,
                link: 145,
            })
        });
        SetTimer(Some(hwnd), 1, 100, None);
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        #[cfg(test)]
        {
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)?;
            let _ = UpdateWindow(hwnd);
            let mut client = RECT::default();
            GetClientRect(hwnd, &mut client)?;
            println!(
                "Recorder client {} x {}, dpi {}",
                client.right,
                client.bottom,
                GetDpiForWindow(hwnd)
            );
            assert_eq!(
                client.right,
                ((206 * GetDpiForWindow(hwnd) + 48) / 96) as i32
            );
            assert_eq!(
                client.bottom,
                ((30 * GetDpiForWindow(hwnd) + 48) / 96) as i32
            );
            PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0))?;
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if hotkey {
            let _ = UnregisterHotKey(Some(hwnd), 1);
        }
        DestroyWindow(hwnd)?;
        CoUninitialize();
        Ok(())
    }
}
#[test]
#[ignore = "opens and closes a Recorder window"]
fn window_smoke() -> Res<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    launch()
}
use std::sync::atomic::Ordering;
