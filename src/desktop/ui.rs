use super::*;
use crate::draw::{self, Canvas};
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, HotKey, Modifiers},
};
use std::{
    process::Command,
    sync::{
        Arc,
        atomic::Ordering,
        mpsc::{self, Receiver},
    },
    thread,
    time::Duration,
};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key, NamedKey},
    window::{CursorIcon, Fullscreen, Window, WindowId},
};

struct View {
    surface: softbuffer::Surface<Arc<Window>, Arc<Window>>,
    window: Arc<Window>,
}
impl View {
    fn new(el: &ActiveEventLoop, attrs: winit::window::WindowAttributes) -> Res<Self> {
        let window = Arc::new(el.create_window(attrs)?);
        let ctx = softbuffer::Context::new(window.clone())?;
        let surface = softbuffer::Surface::new(&ctx, window.clone())?;
        Ok(Self { surface, window })
    }
    fn paint(
        &mut self,
        font: &ab_glyph::FontArc,
        origin: Option<Area>,
        draw: impl FnOnce(&paint::Paint<'_>),
    ) -> Res<()> {
        let size = self.window.inner_size();
        let (Some(w), Some(h)) = (
            std::num::NonZeroU32::new(size.width),
            std::num::NonZeroU32::new(size.height),
        ) else {
            return Ok(());
        };
        self.surface.resize(w, h)?;
        let mut buffer = self.surface.buffer_mut()?;
        buffer.fill(0xfafafa);
        let p = origin.unwrap_or_default();
        let bounds = Area::new(p.x, p.y, size.width as _, size.height as _);
        draw(&paint::Paint {
            pixels: std::cell::RefCell::new(&mut buffer),
            bounds,
            scale: if origin.is_some() {
                1.
            } else {
                self.window.scale_factor() as f32
            },
            font,
        });
        self.window.pre_present_notify();
        buffer.present()?;
        Ok(())
    }
}
type Reply<T> = Receiver<Result<T, String>>;
fn work<T: Send + 'static>(f: impl FnOnce() -> Res<T> + Send + 'static) -> Reply<T> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(f().map_err(|e| e.to_string()));
    });
    rx
}
fn poll<T>(rx: &Reply<T>) -> Option<Result<T, String>> {
    match rx.try_recv() {
        Ok(r) => Some(r),
        Err(mpsc::TryRecvError::Disconnected) => Some(Err("Worker stopped unexpectedly".into())),
        Err(_) => None,
    }
}
// rfd's Linux message backend shells out to Zenity, even with xdg-portal.
// Keep notices in winit so a minimal desktop can still display capture errors.
struct Notice {
    view: View,
    lines: Vec<String>,
}
impl Notice {
    fn new(el: &ActiveEventLoop, text: String) -> Res<Self> {
        let mut lines = Vec::new();
        for paragraph in text.lines() {
            let mut line = String::new();
            for word in paragraph.split_whitespace() {
                if !line.is_empty() && line.chars().count() + word.chars().count() > 49 {
                    lines.push(std::mem::take(&mut line));
                }
                if !line.is_empty() {
                    line.push(' ')
                }
                line.push_str(word);
            }
            lines.push(line);
        }
        let view = View::new(
            el,
            Window::default_attributes()
                .with_title("Recorder")
                .with_resizable(false)
                .with_inner_size(LogicalSize::new(420, 60 + 18 * lines.len() as i32)),
        )?;
        Ok(Self { view, lines })
    }
    fn paint(&mut self, font: &ab_glyph::FontArc) -> Res<()> {
        self.view.paint(font, None, |c| {
            for (i, line) in self.lines.iter().enumerate() {
                c.text(
                    Area::new(8, 10 + i as i32 * 18, 404, 18),
                    line,
                    0x151515,
                    false,
                )
            }
            let button = Area::new(176, 23 + self.lines.len() as i32 * 18, 68, 24);
            c.rect(button, 0xe0e0e0);
            c.text(button, "OK", 0, false);
        })
    }
}
struct Job {
    stop: Arc<AtomicBool>,
    ready: Receiver<Instant>,
    done: Reply<String>,
}
struct Selector {
    view: View,
    bounds: Area,
    area: Area,
    background: Vec<u32>,
    pos: (i32, i32),
    drag: Option<(Area, u8, (i32, i32))>,
}
impl Selector {
    fn event(&mut self, event: WindowEvent, font: &ab_glyph::FontArc) -> Res<Option<bool>> {
        let m = self.bounds;
        match event {
            WindowEvent::CloseRequested => return Ok(Some(false)),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                match event.logical_key {
                    Key::Named(NamedKey::Escape) => return Ok(Some(false)),
                    Key::Named(NamedKey::Enter) => return Ok(Some(true)),
                    _ => {}
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let (x, y) = (m.x + position.x as i32, m.y + position.y as i32);
                self.pos = (x, y);
                if let Some((a, mode, start)) = self.drag {
                    self.area = a.drag(m, mode, start, self.pos);
                    self.view.window.request_redraw()
                }
                self.view
                    .window
                    .set_cursor(if draw::close_rect(self.area, m).has(x, y) {
                        CursorIcon::Pointer
                    } else {
                        match self.area.hit(x, y) {
                            1 | 2 => CursorIcon::EwResize,
                            4 | 8 => CursorIcon::NsResize,
                            5 | 10 => CursorIcon::NwseResize,
                            6 | 9 => CursorIcon::NeswResize,
                            16 => CursorIcon::Move,
                            _ => CursorIcon::Crosshair,
                        }
                    });
            }
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state,
                ..
            } => {
                let (x, y) = self.pos;
                if state == ElementState::Released {
                    self.drag = None
                } else if draw::close_rect(self.area, m).has(x, y) {
                    return Ok(Some(true));
                } else {
                    self.drag = Some((self.area, self.area.hit(x, y), self.pos))
                }
            }
            WindowEvent::RedrawRequested => self.view.paint(font, Some(m), |c| {
                for (dst, src) in c
                    .pixels
                    .borrow_mut()
                    .chunks_mut(c.bounds.w as usize)
                    .zip(self.background.chunks(m.w as usize))
                {
                    let n = dst.len().min(src.len());
                    dst[..n].copy_from_slice(&src[..n])
                }
                draw::overlay(c, self.area, m)
            })?,
            _ => {}
        }
        Ok(None)
    }
}
struct App {
    settings: Settings,
    save_queue: Sender<String>,
    messages: Sender<String>,
    pending: Receiver<String>,
    notice: Option<Notice>,
    timer: u64,
    font: ab_glyph::FontArc,
    bar: Option<View>,
    hotkey: Option<GlobalHotKeyManager>,
    state: State,
    job: Option<Job>,
    start: Instant,
    closing: bool,
    link: i32,
    pos: (i32, i32),
    menu: bool,
    snapshot: Option<Reply<(Area, Vec<u32>)>>,
    selector: Option<Selector>,
    folder: Option<Reply<Option<PathBuf>>>,
    error: Option<String>,
}
impl App {
    fn save(&self) {
        let _ = self.save_queue.send(self.settings.ini());
    }
    fn message(&self, text: impl ToString) {
        let _ = self.messages.send(text.to_string());
    }
    fn window(&self) -> &Window {
        &self.bar.as_ref().unwrap().window
    }
    fn expand(&mut self, on: bool) {
        self.menu = on;
        let _ = self
            .window()
            .request_inner_size(LogicalSize::new(206, if on { paint::HEIGHT } else { 30 }));
        self.window().request_redraw()
    }
    fn target(&self) -> Target {
        let monitor = self.window().current_monitor().map(|m| {
            let o = m.position();
            let size = m.size();
            Area::new(o.x, o.y, size.width as _, size.height as _)
        });
        #[cfg(target_os = "macos")]
        let display = self.window().current_monitor().map(|m| {
            use winit::platform::macos::MonitorHandleExtMacOS;
            m.native_id()
        });
        Target {
            monitor,
            #[cfg(target_os = "linux")]
            scale: self.window().scale_factor() as f32,
            #[cfg(target_os = "macos")]
            display,
            area: if self.settings.custom {
                self.settings.area
            } else {
                None
            },
        }
    }
    fn toggle(&mut self) {
        if self.selector.is_some() || self.snapshot.is_some() {
            return;
        }
        if self.menu {
            self.expand(false)
        }
        if let Some(job) = &self.job {
            job.stop.store(true, Ordering::Relaxed)
        } else {
            let target = self.target();
            let s = self.settings.clone();
            let stop = Arc::new(AtomicBool::new(false));
            let cancel = stop.clone();
            let (tx, ready) = mpsc::channel();
            let done = work(move || {
                let date = Command::new("/bin/date")
                    .arg("+%Y-%m-%d at %H.%M.%S")
                    .output()?;
                if !date.status.success() {
                    return Err("Cannot read local time".into());
                }
                fs::create_dir_all(&s.folder)?;
                let path = reserve(&s.folder, String::from_utf8(date.stdout)?.trim())?;
                let result = record(&path, &s, target, None, &cancel, Some(tx));
                if result.is_err() && fs::metadata(&path).is_ok_and(|m| m.len() == 0) {
                    let _ = fs::remove_file(path);
                }
                result
            });
            self.job = Some(Job { stop, ready, done });
        }
        self.state.toggle();
        self.window().request_redraw()
    }
    fn choose(&mut self, group: usize, index: usize) {
        match group {
            0 if index == 0 => self.settings.custom = false,
            0 => {
                let mut target = self.target();
                target.area = None;
                self.snapshot = Some(work(move || {
                    // Let the desktop repaint where the menu was before taking the snapshot.
                    thread::sleep(Duration::from_millis(300));
                    let mut s = Settings::new(PathBuf::new());
                    s.cursor = 3;
                    let cap = Capture::new(target, &s)?;
                    let bg = cap
                        .pixels
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|p| {
                            // Same white overlay (alpha 74) as the Windows selector.
                            let lighten = |v: u8| 74 + (u32::from(v) * 181 + 127) / 255;
                            lighten(p[0]) | (lighten(p[1]) << 8) | (lighten(p[2]) << 16)
                        })
                        .collect();
                    Ok((cap.area, bg))
                }));
                return;
            }
            1 => self.settings.fps = FPS[index],
            2 => self.settings.quality = index,
            3 => self.settings.audio = index,
            4 => self.settings.cursor = index,
            5 => {
                let folder = self.settings.folder.clone();
                self.folder = Some(work(move || {
                    Ok(rfd::FileDialog::new().set_directory(folder).pick_folder())
                }));
                return;
            }
            _ => {
                self.message(if self.hotkey.is_some() {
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
                });
                return;
            }
        }
        self.save();
        self.window().request_redraw()
    }
    fn click(&mut self) {
        let (x, y) = self.pos;
        if self.menu {
            self.expand(false);
            if let Some((g, i)) = paint::menu(None, &self.settings, self.pos) {
                self.choose(g, i)
            }
        } else if x < 30 {
            self.toggle()
        } else if (self.link..180).contains(&x) {
            let dir = self.settings.folder.clone();
            let messages = self.messages.clone();
            thread::spawn(move || {
                let cmd = if cfg!(target_os = "macos") {
                    "open"
                } else {
                    "xdg-open"
                };
                match fs::create_dir_all(&dir).and_then(|_| Command::new(cmd).arg(dir).status()) {
                    Ok(status) if status.success() => {}
                    Ok(status) => {
                        let _ = messages.send(format!("{cmd} exited with {status}"));
                    }
                    Err(e) => {
                        let _ = messages.send(e.to_string());
                    }
                }
            });
        } else if x >= 180 && y < 30 && self.state == State::Idle {
            self.expand(true)
        }
    }
    fn handle(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) -> Res<()> {
        if let Some(notice) = &mut self.notice
            && id == notice.view.window.id()
        {
            match event {
                WindowEvent::RedrawRequested => notice.paint(&self.font)?,
                WindowEvent::CloseRequested
                | WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    ..
                }
                | WindowEvent::KeyboardInput { .. } => self.notice = None,
                _ => {}
            }
            return Ok(());
        }
        if let Some(sel) = &mut self.selector {
            if id == sel.view.window.id()
                && let Some(ok) = sel.event(event, &self.font)?
            {
                if ok {
                    self.settings.area = Some(sel.area);
                    self.settings.custom = true;
                    self.save()
                }
                self.selector = None;
            }
            return Ok(());
        }
        if id != self.window().id() {
            return Ok(());
        }
        match event {
            WindowEvent::CloseRequested => {
                if self.job.is_some() {
                    self.closing = true;
                    self.toggle()
                } else {
                    el.exit()
                }
            }
            WindowEvent::Focused(false) if self.menu => self.expand(false),
            WindowEvent::CursorLeft { .. } if self.menu => {
                self.pos = (-1, -1);
                self.window().request_redraw();
            }
            WindowEvent::Resized(_) => self.window().request_redraw(),
            WindowEvent::KeyboardInput { event, .. }
                if self.menu && event.logical_key == Key::Named(NamedKey::Escape) =>
            {
                self.expand(false)
            }
            WindowEvent::CursorMoved { position, .. } => {
                let scale = self.window().scale_factor();
                self.pos = ((position.x / scale) as _, (position.y / scale) as _);
                let x = self.pos.0;
                let active = x < 30
                    || (self.link..180).contains(&x)
                    || (x >= 180 && self.state == State::Idle);
                self.window().set_cursor(if active && self.pos.1 < 30 {
                    CursorIcon::Pointer
                } else {
                    CursorIcon::Default
                });
                if self.menu {
                    self.window().request_redraw()
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if self.snapshot.is_none() => self.click(),
            WindowEvent::RedrawRequested => {
                let name = self
                    .settings
                    .folder
                    .file_name()
                    .unwrap_or(self.settings.folder.as_os_str())
                    .to_string_lossy();
                self.bar.as_mut().unwrap().paint(&self.font, None, |c| {
                    self.timer = self.start.elapsed().as_secs();
                    self.link = draw::bar(c, self.state, self.timer, &name);
                    if self.menu {
                        paint::menu(Some(c), &self.settings, self.pos);
                    }
                })?;
            }
            _ => {}
        }
        Ok(())
    }
    fn tick(&mut self, el: &ActiveEventLoop) -> Res<()> {
        if self.bar.is_none() {
            return Ok(());
        }
        if self.notice.is_none()
            && let Ok(text) = self.pending.try_recv()
        {
            if self.closing {
                eprintln!("{text}")
            } else {
                match Notice::new(el, text) {
                    Ok(notice) => self.notice = Some(notice),
                    Err(e) => eprintln!("Cannot open notice: {e}"),
                }
            }
        }
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if event.state == HotKeyState::Pressed && !self.closing {
                self.toggle()
            }
        }
        if let Some(job) = &self.job {
            if self.state == State::Starting
                && let Ok(t) = job.ready.try_recv()
            {
                self.state = State::Recording;
                self.start = t;
                self.window().request_redraw();
            }
            if let Some(result) = poll(&job.done) {
                self.state = State::Idle;
                self.job = None;
                self.window().request_redraw();
                if let Err(e) = result {
                    if self.closing {
                        eprintln!("{e}")
                    } else {
                        self.message(e)
                    }
                }
                if self.closing {
                    el.exit()
                }
            }
            if self.state == State::Recording && self.start.elapsed().as_secs() != self.timer {
                self.window().request_redraw();
            }
        }
        if let Some(result) = self.folder.as_ref().and_then(poll) {
            self.folder = None;
            if let Some(p) = result? {
                self.settings.folder = p;
                self.save();
                self.window().request_redraw()
            }
        }
        if let Some(result) = self.snapshot.as_ref().and_then(poll) {
            self.snapshot = None;
            let (m, background) = result?;
            if m.w < 228 || m.h < 64 {
                return Err("Display too small for area selection".into());
            }
            let area = self
                .settings
                .area
                .and_then(|a| a.clip(m))
                .unwrap_or_else(|| {
                    Area::new(m.x + m.w / 8, m.y + m.h / 8, m.w * 3 / 4, m.h * 3 / 4)
                });
            let view = View::new(
                el,
                Window::default_attributes()
                    .with_title("Recording Area")
                    .with_fullscreen(Some(Fullscreen::Borderless(
                        self.window().current_monitor(),
                    ))),
            )?;
            self.selector = Some(Selector {
                view,
                bounds: m,
                area,
                background,
                pos: (0, 0),
                drag: None,
            });
        }
        Ok(())
    }
}
impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.bar.is_some() {
            return;
        }
        match View::new(
            el,
            Window::default_attributes()
                .with_title("Recorder")
                .with_window_icon(winit::window::Icon::from_rgba(icon::rgba(64), 64, 64).ok())
                .with_inner_size(LogicalSize::new(206, 30))
                .with_resizable(false),
        ) {
            Ok(bar) => self.bar = Some(bar),
            Err(e) => {
                self.error = Some(e.to_string());
                el.exit();
                return;
            }
        }
        if !native::wayland()
            && let Ok(manager) = GlobalHotKeyManager::new()
            && manager
                .register(HotKey::new(
                    Some(Modifiers::CONTROL | Modifiers::SHIFT),
                    Code::F9,
                ))
                .is_ok()
        {
            self.hotkey = Some(manager)
        }
    }
    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Err(e) = self.handle(el, id, event) {
            self.message(e)
        }
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if let Err(e) = self.tick(el) {
            self.message(e)
        }
        el.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(50),
        ))
    }
}
pub(super) fn run() -> Res<()> {
    let (settings, path) = settings()?;
    let (save_queue, changes) = mpsc::channel::<String>();
    let (messages, pending) = mpsc::channel();
    let errors = messages.clone();
    let saver = thread::spawn(move || {
        for contents in changes {
            if let Err(e) = fs::write(&path, contents) {
                let _ = errors.send(e.to_string());
            }
        }
    });
    let mut app = App {
        settings,
        save_queue,
        messages,
        pending,
        notice: None,
        timer: 0,
        font: paint::font()?,
        bar: None,
        hotkey: None,
        state: State::Idle,
        job: None,
        start: Instant::now(),
        closing: false,
        link: 145,
        pos: (0, 0),
        menu: false,
        snapshot: None,
        selector: None,
        folder: None,
        error: None,
    };
    EventLoop::new()?.run_app(&mut app)?;
    drop(app.save_queue);
    saver
        .join()
        .map_err(|_| "Settings worker stopped unexpectedly")?;
    if let Some(error) = app.error {
        return Err(error.into());
    }
    Ok(())
}
