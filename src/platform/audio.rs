use super::*;
use windows::Win32::{
    Media::Audio::*,
    System::{Com::*, Performance::*},
};
struct Device {
    client: IAudioClient,
    reader: IAudioCaptureClient,
}
impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}
impl Device {
    fn open(loopback: bool) -> windows::core::Result<Self> {
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let endpoint = devices
                .GetDefaultAudioEndpoint(if loopback { eRender } else { eCapture }, eConsole)?;
            let client: IAudioClient = endpoint.Activate(CLSCTX_ALL, None)?;
            let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
                | if loopback {
                    AUDCLNT_STREAMFLAGS_LOOPBACK
                } else {
                    0
                };
            let fmt = WAVEFORMATEX {
                wFormatTag: 1,
                nChannels: 2,
                nSamplesPerSec: 48000,
                nAvgBytesPerSec: 192000,
                nBlockAlign: 4,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 5_000_000, 0, &fmt, None)?;
            let reader = client.GetService()?;
            Ok(Self { client, reader })
        }
    }
}
pub struct Mixer {
    devices: Vec<Device>,
    origin: i64,
    sent: u64,
    pending: Vec<i32>,
}
impl Mixer {
    pub fn new(mode: usize) -> Res<Self> {
        let mut devices = vec![];
        for (mask, name) in [(1, "system playback"), (2, "microphone")] {
            if mode & mask != 0 {
                devices.push(
                    Device::open(mask == 1)
                        .map_err(|e| format!("Cannot open default {name} device: {e}"))?,
                )
            }
        }
        Ok(Self {
            devices,
            origin: 0,
            sent: 0,
            pending: vec![],
        })
    }
    pub fn start(&mut self) -> Res<()> {
        unsafe {
            for d in &self.devices {
                d.client.Start()?
            }
            let (mut now, mut freq) = (0, 0);
            QueryPerformanceFrequency(&mut freq)?;
            QueryPerformanceCounter(&mut now)?;
            self.origin = (now as i128 * 10_000_000 / freq as i128) as i64;
            Ok(())
        }
    }
    pub fn pump(&mut self, sink: &sink::Sink, until: u64, finish: bool) -> Res<()> {
        unsafe {
            if !sink.has_audio() {
                return Ok(());
            }
            for d in &self.devices {
                if finish {
                    d.client.Stop()?
                }
                while d.reader.GetNextPacketSize()? > 0 {
                    let (mut ptr, mut n, mut flags, mut pos) = (std::ptr::null_mut(), 0, 0, 0);
                    d.reader
                        .GetBuffer(&mut ptr, &mut n, &mut flags, None, Some(&mut pos))?;
                    let start = if flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0 {
                        until as i64 - n as i64
                    } else {
                        (pos as i64 - self.origin) * 48 / 10000
                    };
                    let offset = (start - self.sent as i64) * 2;
                    if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 == 0
                        && !ptr.is_null()
                        && offset < ((until.saturating_sub(self.sent) + 48000) * 2) as i64
                    {
                        let data = std::slice::from_raw_parts(ptr.cast::<i16>(), n as usize * 2);
                        let end = (offset + data.len() as i64).max(0) as usize;
                        if end > self.pending.len() {
                            self.pending.resize(end, 0)
                        }
                        for (i, &sample) in data.iter().enumerate() {
                            if offset + i as i64 >= 0 {
                                self.pending[(offset + i as i64) as usize] += sample as i32
                            }
                        }
                    }
                    d.reader.ReleaseBuffer(n)?;
                }
            }
            let target = if finish {
                until
            } else {
                until.saturating_sub(4800)
            };
            while self.sent < target {
                let n = (target - self.sent).min(4800) as usize * 2;
                if self.pending.len() < n {
                    self.pending.resize(n, 0)
                }
                let samples: Vec<_> = self
                    .pending
                    .drain(..n)
                    .map(|x| {
                        (if self.devices.len() > 1 { x / 2 } else { x }).clamp(-32768, 32767) as i16
                    })
                    .collect();
                sink.pcm(&samples, self.sent)?;
                self.sent += n as u64 / 2
            }
            Ok(())
        }
    }
}
