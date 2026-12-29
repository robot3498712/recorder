use crate::model::{due, ticks};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
    thread,
    time::{Duration, Instant},
};
pub type Res<T> = Result<T, Box<dyn std::error::Error>>;

// A backend retains the most recent image, even while the desktop is idle.
pub trait Media {
    fn start_audio(&mut self) -> Res<()>;
    fn update(&mut self) -> Res<(u64, bool)>;
    fn encode(&mut self, start: i64, end: i64) -> Res<()>;
    fn audio_until(&mut self, frames: u64, finish: bool) -> Res<()>;
}
pub struct Stats {
    pub captured: u64,
    pub encoded: u64,
    pub repeated: u64,
    pub dropped: u64,
}
pub fn pace(
    media: &mut impl Media,
    fps: u32,
    seconds: Option<u32>,
    stop: &AtomicBool,
    ready: Option<Sender<Instant>>,
) -> Res<Stats> {
    // The first sample negotiates the encoder before the recording clock starts.
    media.start_audio()?;
    let start = Instant::now();
    if let Some(tx) = ready {
        let _ = tx.send(start);
    }
    let limit = seconds.map_or(u64::MAX, |n| n as u64 * fps as u64);
    let (mut i, mut repeated, mut dropped, mut captured) = (1u64, 0u64, 0u64, 0u64);
    while i < limit && !stop.load(Ordering::Relaxed) {
        let target = Duration::from_nanos((i * 1_000_000_000).div_ceil(fps as u64));
        if let Some(delay) = target.checked_sub(start.elapsed()) {
            thread::sleep(delay.min(Duration::from_millis(10)));
            continue;
        }
        let now = due(start.elapsed(), fps).min(limit - 1);
        // Drop missed capture opportunities. Emit the previous image for each
        // missed slot so every MP4 sample stays on the same rational CFR grid.
        dropped += now - i;
        while i < now {
            media.encode(ticks(i, fps), ticks(i + 1, fps))?;
            repeated += 1;
            i += 1;
            media.audio_until(i * 48000 / fps as u64, false)?;
        }
        let (n, changed) = media.update()?;
        captured += n;
        if !changed {
            repeated += 1
        }
        media.encode(ticks(i, fps), ticks(i + 1, fps))?;
        i += 1;
        media.audio_until(i * 48000 / fps as u64, false)?;
    }
    if let Some(seconds) = seconds {
        thread::sleep(Duration::from_secs(seconds as _).saturating_sub(start.elapsed()))
    }
    media.audio_until(i * 48000 / fps as u64, true)?;
    Ok(Stats {
        captured,
        encoded: i,
        repeated,
        dropped,
    })
}
