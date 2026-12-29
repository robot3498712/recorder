mod icon;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod native;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod native;
mod paint;
mod ui;
use crate::{
    engine::{self, Media, Res},
    model::*,
    shapes,
};
use native::{Capture, Writer};
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, mpsc::Sender},
    time::Instant,
};

pub fn run() -> Res<()> {
    crate::cli::run(
        ui::run,
        || Ok(None),
        |p, s, a, n| {
            record(
                p,
                s,
                Target {
                    monitor: None,
                    #[cfg(target_os = "linux")]
                    scale: 1.,
                    area: a,
                    #[cfg(target_os = "macos")]
                    display: None,
                },
                Some(n),
                &AtomicBool::new(false),
                None,
            )
        },
    )
}

fn config() -> Res<PathBuf> {
    let home = PathBuf::from(env::var_os("HOME").ok_or("HOME is unset")?);
    #[cfg(target_os = "linux")]
    let dir = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    #[cfg(target_os = "macos")]
    let dir = home.join("Library/Application Support");
    Ok(dir.join("Recorder"))
}

fn settings() -> Res<(Settings, PathBuf)> {
    let mut path = env::current_exe()?.with_file_name("recorder.ini");
    if (cfg!(target_os = "macos")
        && path
            .ancestors()
            .any(|a| a.extension().is_some_and(|s| s == "app")))
        || fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&path)
            .is_err()
    {
        let dir = config()?;
        fs::create_dir_all(&dir)?;
        path = dir.join("recorder.ini");
    }
    let home = PathBuf::from(env::var_os("HOME").ok_or("HOME is unset")?);
    #[cfg(target_os = "macos")]
    let folder = home.join("Movies");
    #[cfg(target_os = "linux")]
    let folder = fs::read_to_string(config()?.with_file_name("user-dirs.dirs"))
        .unwrap_or_default()
        .lines()
        .find_map(|line| {
            let v = line
                .trim()
                .strip_prefix("XDG_VIDEOS_DIR=\"")?
                .strip_suffix('"')?;
            let p = if let Some(rel) = v.strip_prefix("$HOME/") {
                home.join(rel)
            } else {
                PathBuf::from(v)
            };
            p.is_absolute().then_some(p)
        })
        .unwrap_or_else(|| home.join("Videos"));
    Ok((
        Settings::read(folder, &fs::read_to_string(&path).unwrap_or_default()),
        path,
    ))
}

#[derive(Clone, Copy)]
struct Target {
    #[cfg(target_os = "linux")]
    scale: f32,
    #[cfg(target_os = "macos")]
    display: Option<u32>,
    monitor: Option<Area>,
    area: Option<Area>,
}

// Source pixels stay pristine, so moving the pointer cannot leave trails on idle desktops.
struct Pointer {
    images: [Vec<u8>; 2],
    half: i32,
}
impl Pointer {
    fn new(style: usize, scale: f32) -> Self {
        let half = (shapes::CURSOR_HALF * scale).ceil() as i32;
        let side = 2 * half as u32;
        let origin = half as f32 / scale;
        Self {
            half,
            images: std::array::from_fn(|i| {
                shapes::raster(side, side, scale, (origin, origin), &|x, y| {
                    shapes::cursor(x, y, style, i == 1)
                })
            }),
        }
    }
    fn draw(&self, pixels: &mut [u8], area: Area, (x, y, pressed): (i32, i32, bool)) {
        let side = self.half * 2;
        let r = Area::new(x - self.half, y - self.half, side, side);
        if let Some(b) = r.clip(area) {
            for y in b.y..b.bottom() {
                for x in b.x..b.right() {
                    let i = 4 * ((y - r.y) * side + x - r.x) as usize;
                    let j = 4 * ((y - area.y) * area.w + x - area.x) as usize;
                    let src = &self.images[pressed as usize][i..i + 4];
                    for k in 0..3 {
                        pixels[j + k] = src[k].saturating_add(
                            (pixels[j + k] as u16 * (255 - src[3] as u16) / 255) as u8,
                        );
                    }
                }
            }
        }
    }
}

struct Pipeline {
    source: Capture,
    writer: Writer,
    pointer: Option<Pointer>,
    last: Option<(i32, i32, bool)>,
    frame: Vec<u8>,
    samples: u64,
}
impl Media for Pipeline {
    fn start_audio(&mut self) -> Res<()> {
        self.source.start_audio()
    }
    fn update(&mut self) -> Res<(u64, bool)> {
        let n = self.source.update()?;
        let pos = if self.pointer.is_some() {
            self.source
                .pointer()?
                .filter(|&(x, y, _)| self.source.area.has(x, y))
        } else {
            None
        };
        let changed = n > 0 || pos != self.last || self.frame.is_empty();
        if changed {
            self.frame.clone_from(&self.source.pixels);
            if let (Some(p), Some(pos)) = (&self.pointer, pos) {
                p.draw(&mut self.frame, self.source.area, pos)
            }
            self.last = pos;
        }
        Ok((n, changed))
    }
    fn encode(&mut self, start: i64, end: i64) -> Res<()> {
        self.writer.video(&self.frame, start, end)
    }
    fn audio_until(&mut self, frames: u64, finish: bool) -> Res<()> {
        // Stay 100 ms behind while recording, so late audio packets do not turn into gaps.
        let frames = if finish {
            frames
        } else {
            frames.saturating_sub(4800)
        };
        while self.samples < frames {
            let count = (frames - self.samples).min(4800) as usize;
            if let Some(pcm) = self.source.audio(count)? {
                self.writer.audio(&pcm, self.samples)?;
            }
            self.samples += count as u64;
        }
        Ok(())
    }
}
fn record(
    path: &Path,
    s: &Settings,
    target: Target,
    seconds: Option<u32>,
    stop: &AtomicBool,
    ready: Option<Sender<Instant>>,
) -> Res<String> {
    let source = Capture::new(target, s)?;
    let writer = Writer::new(path, s, source.area)?;
    let pointer =
        (s.cursor != 3 && !native::wayland()).then(|| Pointer::new(s.cursor, source.scale));
    let mut pipe = Pipeline {
        source,
        writer,
        pointer,
        last: None,
        frame: Vec::new(),
        samples: 0,
    };
    pipe.update()?;
    pipe.encode(0, ticks(1, s.fps))?;
    let result = engine::pace(&mut pipe, s.fps, seconds, stop, ready);
    let finalized = pipe.writer.finish();
    let engine::Stats {
        captured,
        encoded,
        repeated,
        dropped,
    } = result?;
    finalized?;
    Ok(format!(
        "captured={}\nencoded={encoded}\nrepeated={repeated}\ndropped={dropped}\nencoder={}\n",
        captured + 1,
        pipe.writer.encoder
    ))
}
