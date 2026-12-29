use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
    time::Duration,
};
pub const FPS: [u32; 6] = [60, 50, 30, 25, 20, 10];
pub const QUALITY: [&str; 3] = ["very-high", "high", "standard"];
pub const AUDIO: [&str; 4] = ["none", "system", "mic", "both"];
pub const CURSOR: [&str; 4] = ["black", "white", "yellow", "none"];
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl Area {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    pub fn parse(s: &str) -> Option<Self> {
        let [x, y, w, h]: [i32; 4] = s
            .split(',')
            .map(str::parse)
            .collect::<Result<Vec<_>, _>>()
            .ok()?
            .try_into()
            .ok()?;
        (w >= 2 && h >= 2 && [x, y, w, h].iter().all(|n| n.unsigned_abs() < 1_000_000))
            .then_some(Self::new(x, y, w, h))
    }
    pub fn right(self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(self) -> i32 {
        self.y + self.h
    }
    pub fn has(self, x: i32, y: i32) -> bool {
        (self.x..self.right()).contains(&x) && (self.y..self.bottom()).contains(&y)
    }
    pub fn clip(self, m: Self) -> Option<Self> {
        let x = self.x.max(m.x);
        let y = self.y.max(m.y);
        let w = self.right().min(m.right()) - x;
        let h = self.bottom().min(m.bottom()) - y;
        (w >= 2 && h >= 2).then_some(Self::new(x, y, w, h))
    }
    pub fn even(self) -> Self {
        Self {
            w: self.w & !1,
            h: self.h & !1,
            ..self
        }
    }
    pub fn hit(self, x: i32, y: i32) -> u8 {
        if x < self.x - 5 || x > self.right() + 5 || y < self.y - 5 || y > self.bottom() + 5 {
            return 0;
        }
        let a = if (x - self.x).abs() <= 5 {
            1
        } else if (x - self.right()).abs() <= 5 {
            2
        } else {
            0
        };
        let b = if (y - self.y).abs() <= 5 {
            4
        } else if (y - self.bottom()).abs() <= 5 {
            8
        } else {
            0
        };
        if a + b == 0 { 16 } else { a + b }
    }
    pub fn drag(self, m: Self, mode: u8, (sx, sy): (i32, i32), (x, y): (i32, i32)) -> Self {
        if mode == 16 {
            return Self {
                x: (self.x + x - sx).clamp(m.x, m.right() - self.w),
                y: (self.y + y - sy).clamp(m.y, m.bottom() - self.h),
                ..self
            };
        }
        let (mut l, mut t, mut r, mut b) = (self.x, self.y, self.right(), self.bottom());
        if mode == 0 {
            l = sx;
            t = sy;
            r = x;
            b = y
        }
        if mode & 1 != 0 {
            l = x
        }
        if mode & 2 != 0 {
            r = x
        }
        if mode & 4 != 0 {
            t = y
        }
        if mode & 8 != 0 {
            b = y
        }
        let left = l.min(r).clamp(m.x, m.right() - 2);
        let top = t.min(b).clamp(m.y, m.bottom() - 2);
        Self::new(
            left,
            top,
            l.max(r).clamp(left + 2, m.right()) - left,
            t.max(b).clamp(top + 2, m.bottom()) - top,
        )
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub folder: PathBuf,
    pub fps: u32,
    pub quality: usize,
    pub audio: usize,
    pub cursor: usize,
    pub area: Option<Area>,
    pub custom: bool,
}
impl Settings {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            fps: 30,
            quality: 1,
            audio: 0,
            cursor: 2,
            area: None,
            custom: false,
        }
    }
    pub fn set(&mut self, key: &str, v: &str) -> Option<()> {
        match key {
            "fps" => self.fps = v.parse().ok().filter(|n| FPS.contains(n))?,
            "quality" => self.quality = QUALITY.iter().position(|&s| s == v)?,
            "audio" => self.audio = AUDIO.iter().position(|&s| s == v)?,
            "cursor" => self.cursor = CURSOR.iter().position(|&s| s == v)?,
            "area" => self.area = Some(Area::parse(v)?),
            "custom" => self.custom = v.parse().ok()?,
            "folder" if Path::new(v).is_absolute() && Path::new(v).is_dir() => {
                self.folder = v.into()
            }
            _ => return None,
        }
        Some(())
    }
    pub fn read(folder: PathBuf, s: &str) -> Self {
        let mut o = Self::new(folder);
        for line in s.lines() {
            if let Some((k, v)) = line.split_once('=') {
                o.set(k, v);
            }
        }
        o.custom &= o.area.is_some();
        o
    }
    pub fn ini(&self) -> String {
        let a = self.area.unwrap_or_default();
        format!(
            "fps={}\nquality={}\naudio={}\ncursor={}\nfolder={}\ncustom={}\narea={},{},{},{}\n",
            self.fps,
            QUALITY[self.quality],
            AUDIO[self.audio],
            CURSOR[self.cursor],
            self.folder.display(),
            self.custom,
            a.x,
            a.y,
            a.w,
            a.h
        )
    }
    pub fn level(&self) -> u32 {
        [90, 80, 65][self.quality]
    }
    pub fn bitrate(&self, a: Area) -> u32 {
        ([32., 16., 8.][self.quality]
            * (a.w as f64 * a.h as f64 / 2073600.)
            * (self.fps as f64 / 30.).sqrt()
            * 1e6)
            .clamp(400000., 200000000.) as u32
    }
}
pub fn reserve(dir: &Path, stamp: &str) -> io::Result<PathBuf> {
    for i in 0..10000 {
        let suffix = if i == 0 {
            String::new()
        } else {
            format!(" ({i})")
        };
        let p = dir.join(format!("ScreenRecording {stamp}{suffix}.mp4"));
        match File::create_new(&p) {
            Ok(_) => return Ok(p),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}
pub fn ticks(n: u64, rate: u32) -> i64 {
    (n * 10_000_000 / u64::from(rate)) as i64
}
pub fn due(t: Duration, fps: u32) -> u64 {
    (t.as_nanos() * fps as u128 / 1_000_000_000) as u64
}
#[derive(Default, PartialEq, Eq, Clone, Copy)]
pub enum State {
    #[default]
    Idle,
    Starting,
    Recording,
    Stopping,
}
impl State {
    pub fn toggle(&mut self) {
        *self = match self {
            Self::Idle => Self::Starting,
            Self::Starting | Self::Recording | Self::Stopping => Self::Stopping,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings() {
        let d = Settings::new(PathBuf::new());
        assert_eq!(
            Settings::read(
                PathBuf::new(),
                "fps=0\ncursor=X\narea=bad\ncustom=true\naudio=6"
            ),
            d
        );
        let a = Settings::read(
            PathBuf::new(),
            "area=-120,20,99,51\ncustom=true\nfps=60\naudio=both",
        );
        assert!(a.custom);
        assert_eq!(a, Settings::read(PathBuf::new(), &a.ini()))
    }
    #[test]
    fn geometry() {
        let m = Area::new(-1920, 0, 1920, 1080);
        let a = Area::new(-301, 9, 333, 51).clip(m).unwrap();
        assert_eq!(a.even(), Area::new(-301, 9, 300, 50));
        assert_eq!(a.drag(m, 16, (0, 0), (-2000, -10)).x, -1920);
        assert_eq!(a.drag(m, 5, (-301, 9), (-400, 2)).w, 400);
        assert!(Area::new(0, 0, 100, 100).clip(m).is_none())
    }
    #[test]
    fn pacing() {
        for f in FPS {
            assert_eq!(ticks(3600 * f as u64, f), 36_000_000_000);
            assert_eq!(due(Duration::from_millis(1550), f), 155 * f as u64 / 100);
            assert_eq!(
                (0..f as u64)
                    .map(|i| ticks(i + 1, f) - ticks(i, f))
                    .sum::<i64>(),
                10_000_000
            )
        }
    }
    #[test]
    fn naming() {
        let dir = std::env::temp_dir().join(format!("rec-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let s = "2026-01-01 at 12.30.45";
        let p = reserve(&dir, s).unwrap();
        let q = reserve(&dir, s).unwrap();
        assert!(q.ends_with("ScreenRecording 2026-01-01 at 12.30.45 (1).mp4"));
        std::fs::remove_file(p).unwrap();
        std::fs::remove_file(q).unwrap();
        std::fs::remove_dir(dir).unwrap()
    }
}
