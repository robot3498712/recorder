use crate::model::{Area, State};
use crate::shapes::{self, Rgba};
pub trait Canvas {
    fn rect(&self, a: Area, color: u32);
    fn text(&self, a: Area, label: &str, color: u32, underline: bool);
    /// Blends smooth artwork over `a`. The shape sees coordinates relative to the centre.
    fn image(&self, a: Area, shape: &dyn Fn(f32, f32) -> Rgba);
    fn width(&self, label: &str) -> i32;
}
pub fn bar(c: &impl Canvas, state: State, secs: u64, folder: &str) -> i32 {
    for y in 0..30 {
        let v = if y < 15 { 64 - y } else { 31 - (y - 15) / 2 };
        c.rect(Area::new(0, y, 206, 1), v as u32 * 0x010101)
    }
    let stop = state != State::Idle;
    c.image(Area::new(3, 2, 26, 26), &|x, y| shapes::button(x, y, stop));
    let timer = match state {
        State::Idle => "--:--".into(),
        State::Recording => format!("{:02}:{:02}", secs / 60, secs % 60),
        State::Starting => "Starting".into(),
        State::Stopping => "Saving".into(),
    };
    c.text(Area::new(31, 0, 49, 30), &timer, 0xffffff, false);
    let w = c.width(folder).clamp(10, 72);
    let left = 176 - w;
    let into = c.width("Into");
    c.text(
        Area::new(left - into - 3, 0, into, 30),
        "Into",
        0xffffff,
        false,
    );
    c.text(Area::new(left, 0, w, 30), folder, 0xffffff, true);
    c.image(Area::new(185, 11, 14, 8), &|x, y| {
        shapes::chevron(x, y, !stop)
    });
    left
}
pub fn close_rect(a: Area, m: Area) -> Area {
    Area::new(
        (a.x + a.w / 2 - 29).clamp(m.x + 85, m.right() - 143),
        (a.y + a.h / 2 + 14).clamp(m.y + 32, m.bottom() - 22),
        58,
        21,
    )
}
pub fn overlay(c: &impl Canvas, a: Area, m: Area) {
    for x in (a.x..a.right()).step_by(10) {
        for y in [a.y, a.bottom() - 3] {
            c.rect(Area::new(x, y, 5, 3), 0)
        }
    }
    for y in (a.y..a.bottom()).step_by(10) {
        for x in [a.x, a.right() - 3] {
            c.rect(Area::new(x, y, 3, 5), 0)
        }
    }
    let b = close_rect(a, m);
    let label = Area::new(b.x - 85, b.y - 31, 228, 30);
    c.rect(label, 0x646464);
    c.text(
        label,
        &format!("Recording Area: {}, {}; {} x {}", a.x, a.y, a.w, a.h),
        0xffffff,
        false,
    );
    c.rect(b, 0xaaaaaa);
    c.rect(Area::new(b.x + 1, b.y + 1, b.w - 2, b.h - 2), 0xfafafa);
    c.text(b, "Close", 0, false);
}
