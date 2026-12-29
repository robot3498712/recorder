use super::*;
use crate::draw::Canvas;
use ab_glyph::{Font, FontArc, ScaleFont};
use std::cell::RefCell;

pub(super) fn font() -> Res<FontArc> {
    for path in [
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/System/Library/Fonts/Helvetica.ttc",
        "/System/Library/Fonts/SFNS.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation2/LiberationSans-Regular.ttf",
    ] {
        if let Ok(bytes) = fs::read(path)
            && let Ok(font) = FontArc::try_from_vec(bytes)
        {
            return Ok(font);
        }
    }
    #[cfg(target_os = "linux")]
    if let Ok(result) = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", "sans"])
        .output()
    {
        return Ok(FontArc::try_from_vec(fs::read(String::from_utf8(
            result.stdout,
        )?)?)?);
    }
    Err("No system font found. Install DejaVu Sans.".into())
}
pub(super) struct Paint<'a> {
    pub pixels: RefCell<&'a mut [u32]>,
    pub bounds: Area,
    pub scale: f32,
    pub font: &'a FontArc,
}
impl Paint<'_> {
    fn physical(&self, a: Area) -> Area {
        let f = |v: i32| (v as f32 * self.scale).round() as i32;
        Area::new(
            f(a.x),
            f(a.y),
            f(a.right()) - f(a.x),
            f(a.bottom()) - f(a.y),
        )
    }
    fn index(&self, x: i32, y: i32) -> usize {
        ((y - self.bounds.y) * self.bounds.w + x - self.bounds.x) as usize
    }
    fn blend(&self, x: i32, y: i32, c: u32, alpha: u32) {
        if !self.bounds.has(x, y) {
            return;
        }
        let mut buf = self.pixels.borrow_mut();
        let d = &mut buf[self.index(x, y)];
        let mix = |shift: u32| {
            let source = (c >> shift) & 255;
            let previous = (*d >> shift) & 255;
            ((previous * (255 - alpha) + source * alpha) / 255) << shift
        };
        *d = mix(0) | mix(8) | mix(16);
    }
}
impl Canvas for Paint<'_> {
    fn rect(&self, a: Area, color: u32) {
        let a = self.physical(a);
        let b = self.bounds;
        let l = a.x.max(b.x);
        let r = a.right().min(b.right());
        if l >= r {
            return;
        }
        let mut buf = self.pixels.borrow_mut();
        for y in a.y.max(b.y)..a.bottom().min(b.bottom()) {
            buf[self.index(l, y)..self.index(r, y)].fill(color);
        }
    }
    fn width(&self, label: &str) -> i32 {
        let f = self.font.as_scaled(13.);
        label
            .chars()
            .map(|c| f.h_advance(f.glyph_id(c)))
            .sum::<f32>()
            .ceil() as i32
    }
    fn text(&self, a: Area, label: &str, color: u32, underline: bool) {
        let w = self.width(label).min(a.w);
        if underline {
            self.rect(
                Area::new(a.x + (a.w - w) / 2, a.y + a.h / 2 + 7, w, 1),
                color,
            )
        }
        let b = self.physical(a);
        let f = self.font.as_scaled(13. * self.scale);
        let mut left = b.x as f32 + (b.w as f32 - w as f32 * self.scale) * 0.5;
        for c in label.chars() {
            let mut g = f.scaled_glyph(c);
            g.position.x = left;
            g.position.y = (b.y as f32 + (b.h as f32 + f.ascent() + f.descent()) * 0.5).round();
            left += f.h_advance(g.id);
            if let Some(outline) = f.outline_glyph(g) {
                let p = outline.px_bounds().min;
                outline.draw(|x, y, coverage| {
                    let (x, y) = (p.x as i32 + x as i32, p.y as i32 + y as i32);
                    if b.has(x, y) {
                        self.blend(x, y, color, (coverage * 255.) as u32)
                    }
                })
            }
            if left >= b.right() as f32 {
                break;
            }
        }
    }
    fn image(&self, a: Area, shape: &dyn Fn(f32, f32) -> shapes::Rgba) {
        let b = self.physical(a);
        let data = shapes::raster(
            b.w as _,
            b.h as _,
            self.scale,
            (a.w as f32 / 2., a.h as f32 / 2.),
            shape,
        );
        for (i, p) in data.as_chunks::<4>().0.iter().enumerate() {
            let x = b.x + i as i32 % b.w;
            let y = b.y + i as i32 / b.w;
            if self.bounds.has(x, y) {
                let mut buf = self.pixels.borrow_mut();
                let d = &mut buf[self.index(x, y)];
                let ch = |k: usize| {
                    (p[k] as u32 + ((*d >> (8 * k)) & 255) * (255 - p[3] as u32) / 255).min(255)
                };
                *d = ch(0) | (ch(1) << 8) | (ch(2) << 16)
            }
        }
    }
}

const LABELS: [&[&str]; 7] = [
    &["Entire Screen", "Custom Area..."],
    &["60 FPS", "50 FPS", "30 FPS", "25 FPS", "20 FPS", "10 FPS"],
    &["Very High Quality", "High Quality", "Standard Quality"],
    &[
        "No Audio",
        "System Sound",
        "Microphone",
        "System Sound + Microphone",
    ],
    &["Black Cursor", "White Cursor", "Yellow Cursor", "No Cursor"],
    &["Output Folder..."],
    &["About"],
];
pub(super) const HEIGHT: i32 = 30 + 21 * 21 + 6 * 7;
pub(super) fn menu(c: Option<&Paint<'_>>, s: &Settings, pos: (i32, i32)) -> Option<(usize, usize)> {
    let selected = [
        s.custom as usize,
        FPS.iter().position(|v| *v == s.fps).unwrap_or(2),
        s.quality,
        s.audio,
        s.cursor,
        1,
        1,
    ];
    let mut y = 30;
    let mut hit = None;
    for (group, labels) in LABELS.iter().enumerate() {
        if group != 0 {
            if let Some(c) = c {
                c.rect(Area::new(5, y + 3, 196, 1), 0xcccccc)
            }
            y += 7;
        }
        for (i, label) in labels.iter().enumerate() {
            let a = Area::new(0, y, 206, 21);
            let hover = a.has(pos.0, pos.1);
            if hover {
                hit = Some((group, i))
            }
            if let Some(c) = c {
                if hover {
                    c.rect(a, 0xcce8ff)
                }
                if selected[group] == i {
                    c.image(Area::new(6, y + 6, 9, 9), &|x, y| {
                        [0., 0., 0., if x.hypot(y) < 3. { 1. } else { 0. }]
                    })
                }
                c.text(
                    Area::new(21, y, c.width(label).min(184), 21),
                    label,
                    0x151515,
                    false,
                );
            }
            y += 21;
        }
    }
    hit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_rows_and_separators() {
        let s = Settings::new(PathBuf::new());
        let hit = |y| menu(None, &s, (100, y));
        assert_eq!(hit(29), None);
        assert_eq!(hit(30), Some((0, 0)));
        assert_eq!(hit(61), Some((0, 1)));
        assert_eq!(hit(72), None);
        assert_eq!(hit(79), Some((1, 0)));
        assert_eq!(hit(HEIGHT - 1), Some((6, 0)));
        assert_eq!(hit(HEIGHT), None);
    }

    #[test]
    fn physical_pixels_and_negative_display_origin() {
        let font = font().unwrap();
        let mut pixels = [0; 32];
        let c = Paint {
            pixels: RefCell::new(&mut pixels),
            bounds: Area::new(-8, 0, 8, 4),
            scale: 2.,
            font: &font,
        };
        c.rect(Area::new(-5, 1, 2, 1), 0x123456);
        assert_eq!(&pixels[16..19], &[0x123456, 0x123456, 0]);
        assert_eq!(pixels.iter().filter(|&&p| p != 0).count(), 4);
    }
}
