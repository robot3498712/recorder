use super::*;
use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchQueueAttr};
use objc2::{
    AnyThread, DefinedClass, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool, ProtocolObject},
};
use objc2_av_foundation::*;
use objc2_avf_audio::{
    AVEncoderBitRateKey, AVFormatIDKey, AVLinearPCMBitDepthKey, AVLinearPCMIsBigEndianKey,
    AVLinearPCMIsFloatKey, AVLinearPCMIsNonInterleaved, AVNumberOfChannelsKey, AVSampleRateKey,
};
use objc2_core_audio_types::*;
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::*;
use objc2_core_media::*;
use objc2_core_video::*;
use objc2_foundation::{
    NSArray, NSBundle, NSDictionary, NSError, NSNumber, NSObject, NSObjectProtocol, NSString, NSURL,
};
use objc2_screen_capture_kit::*;
use std::{
    collections::VecDeque,
    ptr::{self, NonNull},
    sync::{Mutex, mpsc},
    thread,
    time::Duration,
};
#[path = "apple_writer.rs"]
mod apple_writer;
pub(super) use apple_writer::Writer;
pub(super) fn wayland() -> bool {
    false
}

const SCREEN: &str = "Screen Recording permission denied. Enable Recorder in System Settings > Privacy & Security > Screen Recording (Screen & System Audio Recording), then reopen it.";
const MIC: &str =
    "Enable Recorder in System Settings > Privacy & Security > Microphone and reopen it.";
type Dict = NSDictionary<NSString, AnyObject>;
fn check(status: i32) -> Res<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(format!("Core Media / Core Video status {status}").into())
    }
}

// The completion handler hands an immutable, retained snapshot to one worker.
struct Content(Retained<SCShareableContent>);
unsafe impl Send for Content {}
fn content() -> Res<Retained<SCShareableContent>> {
    if !CGPreflightScreenCaptureAccess() {
        // A permission prompt may outlive this invocation. Never wait for the user.
        thread::spawn(|| {
            CGRequestScreenCaptureAccess();
        });
        return Err(SCREEN.into());
    }
    let (tx, rx) = mpsc::channel();
    let handler = RcBlock::new(move |p: *mut SCShareableContent, e: *mut NSError| {
        let result = unsafe { Retained::retain(p) }
            .map(Content)
            .ok_or_else(|| format!("ScreenCaptureKit: {:?}", unsafe { e.as_ref() }));
        let _ = tx.send(result);
    });
    unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&handler) };
    Ok(rx
        .recv_timeout(Duration::from_secs(8))
        .map_err(|_| "ScreenCaptureKit display discovery timed out")??
        .0)
}

#[derive(Default)]
struct Samples {
    latest: Option<Vec<u8>>,
    frames: u64,
    tracks: [VecDeque<i16>; 2],
    error: Option<String>,
}
struct OutputState {
    crop: Area,
    data: Mutex<Samples>,
}
impl OutputState {
    fn video(&self, sample: &CMSampleBuffer) -> Res<()> {
        // Idle frames have no image. Copy only our rectangle while the IOSurface is locked.
        let Some(image) = (unsafe { sample.image_buffer() }) else {
            return Ok(());
        };
        let a = self.crop;
        if CVPixelBufferGetPixelFormatType(&image) != kCVPixelFormatType_32BGRA
            || CVPixelBufferGetWidth(&image) < a.right() as usize
            || CVPixelBufferGetHeight(&image) < a.bottom() as usize
        {
            return Err("ScreenCaptureKit display dimensions changed".into());
        }
        let width = a.w as usize * 4;
        let mut pixels = vec![0; width * a.h as usize];
        unsafe {
            let flags = CVPixelBufferLockFlags::ReadOnly;
            check(CVPixelBufferLockBaseAddress(&image, flags))?;
            let src = CVPixelBufferGetBaseAddress(&image).cast::<u8>();
            let stride = CVPixelBufferGetBytesPerRow(&image);
            let valid = !src.is_null() && stride >= a.right() as usize * 4;
            if valid {
                for (y, row) in pixels.chunks_exact_mut(width).enumerate() {
                    ptr::copy_nonoverlapping(
                        src.add((a.y as usize + y) * stride + 4 * a.x as usize),
                        row.as_mut_ptr(),
                        width,
                    )
                }
            }
            check(CVPixelBufferUnlockBaseAddress(&image, flags))?;
            if !valid {
                return Err("Invalid ScreenCaptureKit BGRA surface".into());
            }
        }
        let mut data = self.data.lock().unwrap();
        data.latest = Some(pixels);
        data.frames += 1;
        Ok(())
    }
    fn audio(&self, sample: &CMSampleBuffer, track: usize) -> Res<()> {
        // ScreenCaptureKit normally delivers planar floats. AVCapture is configured for interleaved floats.
        unsafe {
            let Some(block) = sample.data_buffer() else {
                return Ok(());
            };
            let format = sample.format_description().ok_or("Missing PCM format")?;
            let spec = CMAudioFormatDescriptionGetStreamBasicDescription(&format)
                .as_ref()
                .ok_or("No audio description")?;
            if spec.mFormatID != kAudioFormatLinearPCM
                || spec.mSampleRate != 48000.
                || spec.mBitsPerChannel != 32
                || spec.mFormatFlags & kAudioFormatFlagIsFloat == 0
                || !(1..=2).contains(&spec.mChannelsPerFrame)
            {
                return Err("Expected 48 kHz mono/stereo float PCM".into());
            }
            let n = sample.num_samples() as usize;
            let channels = spec.mChannelsPerFrame as usize;
            let len = block.data_length();
            if n == 0 {
                return Ok(());
            }
            if len < 4 * n * channels {
                return Err("Incomplete PCM buffer".into());
            }
            let mut bytes = vec![0u8; len];
            check(block.copy_data_bytes(0, len, NonNull::from(&mut bytes[0]).cast()))?;
            let planar = spec.mFormatFlags & kAudioFormatFlagIsNonInterleaved != 0;
            let mut data = self.data.lock().unwrap();
            let q = &mut data.tracks[track];
            for i in 0..n {
                for c in 0..2 {
                    let ch = c % channels;
                    let offset = if planar {
                        ch * (len / channels) + 4 * i
                    } else {
                        4 * (i * channels + ch)
                    };
                    let v = f32::from_ne_bytes(bytes[offset..offset + 4].try_into().unwrap());
                    q.push_back((v * 32767.) as i16)
                }
            }
            while q.len() > 192000 {
                q.pop_front();
            }
        }
        Ok(())
    }
    fn report(&self, result: Res<()>) {
        if let Err(e) = result {
            self.data.lock().unwrap().error = Some(e.to_string())
        }
    }
}

// Both frameworks retain their callback queues. No borrowed sample or raw pointer escapes a callback.
define_class!(
    #[unsafe(super = NSObject)]
    #[ivars = OutputState]
    struct Output;
    unsafe impl NSObjectProtocol for Output {}
    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn screen(&self, _stream: &SCStream, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
            let state = self.ivars();
            if kind == SCStreamOutputType::Screen {
                state.report(state.video(sample))
            } else if kind == SCStreamOutputType::Audio {
                state.report(state.audio(sample, 0))
            }
        }
    }
    unsafe impl SCStreamDelegate for Output {
        #[unsafe(method(stream:didStopWithError:))]
        fn stopped(&self, _stream: &SCStream, error: &NSError) {
            self.ivars().data.lock().unwrap().error =
                Some(format!("ScreenCaptureKit stopped: {error:?}"));
        }
    }
    unsafe impl AVCaptureAudioDataOutputSampleBufferDelegate for Output {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn microphone(
            &self,
            _out: &AVCaptureOutput,
            sample: &CMSampleBuffer,
            _connection: &AVCaptureConnection,
        ) {
            self.ivars().report(self.ivars().audio(sample, 1))
        }
    }
);

fn microphone(output: &Output, queue: &DispatchQueue) -> Res<Retained<AVCaptureSession>> {
    unsafe {
        let media = AVMediaTypeAudio.ok_or("AVMediaTypeAudio unavailable")?;
        let auth = AVCaptureDevice::authorizationStatusForMediaType(media);
        if auth == AVAuthorizationStatus::NotDetermined {
            if NSBundle::mainBundle()
                .objectForInfoDictionaryKey(&NSString::from_str("NSMicrophoneUsageDescription"))
                .is_none()
            {
                return Err(format!("Use Recorder.app to request microphone access. {MIC}").into());
            }
            let (tx, rx) = mpsc::channel();
            let callback = RcBlock::new(move |ok: Bool| {
                let _ = tx.send(ok.as_bool());
            });
            AVCaptureDevice::requestAccessForMediaType_completionHandler(media, &callback);
            if rx.recv_timeout(Duration::from_secs(20)) != Ok(true) {
                return Err(MIC.into());
            }
        } else if auth != AVAuthorizationStatus::Authorized {
            return Err(MIC.into());
        }
        let device =
            AVCaptureDevice::defaultDeviceWithMediaType(media).ok_or("No microphone available")?;
        let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&device)
            .map_err(|e| format!("Microphone: {e:?}. {MIC}"))?;
        let session = AVCaptureSession::new();
        if !session.canAddInput(&input) {
            return Err("Cannot add microphone input".into());
        }
        session.addInput(&input);
        let out = AVCaptureAudioDataOutput::new();
        let settings = Dict::from_slices(
            &[
                AVFormatIDKey.unwrap(),
                AVSampleRateKey.unwrap(),
                AVNumberOfChannelsKey.unwrap(),
                AVLinearPCMBitDepthKey.unwrap(),
                AVLinearPCMIsFloatKey.unwrap(),
                AVLinearPCMIsBigEndianKey.unwrap(),
                AVLinearPCMIsNonInterleaved.unwrap(),
            ],
            &[
                &NSNumber::new_u32(kAudioFormatLinearPCM),
                &NSNumber::new_i32(48000),
                &NSNumber::new_i32(1),
                &NSNumber::new_i32(32),
                &NSNumber::new_bool(true),
                &NSNumber::new_bool(false),
                &NSNumber::new_bool(false),
            ],
        );
        out.setAudioSettings(Some(&settings));
        out.setSampleBufferDelegate_queue(Some(ProtocolObject::from_ref(output)), Some(queue));
        if !session.canAddOutput(&out) {
            return Err("Cannot add microphone output".into());
        }
        session.addOutput(&out);
        Ok(session)
    }
}

pub(super) struct Capture {
    pub area: Area,
    pub scale: f32,
    pub pixels: Vec<u8>,
    stream: Retained<SCStream>,
    output: Retained<Output>,
    mic: Option<Retained<AVCaptureSession>>,
    mode: usize,
    bounds: Area,
    origin: (f64, f64),
}
impl Capture {
    pub fn new(target: Target, s: &Settings) -> Res<Self> {
        let content = content()?;
        let id = target.display.unwrap_or_else(|| CGMainDisplayID());
        let rect = CGDisplayBounds(id);
        let mode = CGDisplayCopyDisplayMode(id).ok_or("No active display mode")?;
        let w = CGDisplayMode::pixel_width(Some(&mode));
        let h = CGDisplayMode::pixel_height(Some(&mode));
        let scale = w as f64 / rect.size.width;
        let bounds = target.monitor.unwrap_or(Area::new(0, 0, w as _, h as _));
        let area = target
            .area
            .unwrap_or(bounds)
            .clip(bounds)
            .ok_or("Area outside current display")?
            .even();
        let crop = Area::new(area.x - bounds.x, area.y - bounds.y, area.w, area.h);
        unsafe {
            let display = content
                .displays()
                .iter()
                .find(|d| d.displayID() == id)
                .ok_or("Display missing from ScreenCaptureKit")?;
            let apps: Vec<_> = content
                .applications()
                .iter()
                .filter(|a| a.processID() == std::process::id() as i32)
                .collect();
            let filter = SCContentFilter::initWithDisplay_excludingApplications_exceptingWindows(
                SCContentFilter::alloc(),
                &display,
                &NSArray::from_retained_slice(&apps),
                &NSArray::from_slice(&[]),
            );
            let cfg = SCStreamConfiguration::new();
            cfg.setWidth(w);
            cfg.setHeight(h);
            cfg.setPixelFormat(kCVPixelFormatType_32BGRA);
            cfg.setMinimumFrameInterval(CMTime::new(1, s.fps as i32));
            cfg.setShowsCursor(false);
            let system = s.audio & 1 != 0;
            cfg.setCapturesAudio(system);
            if system {
                cfg.setSampleRate(48000);
                cfg.setChannelCount(2);
                cfg.setExcludesCurrentProcessAudio(true)
            }
            let this = Output::alloc().set_ivars(OutputState {
                crop,
                data: Mutex::default(),
            });
            let output: Retained<Output> = msg_send![super(this), init];
            let stream = SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                &filter,
                &cfg,
                Some(ProtocolObject::from_ref(&*output)),
            );
            let queue = DispatchQueue::new("recorder.samples", DispatchQueueAttr::SERIAL);
            let mic = if s.audio & 2 != 0 {
                Some(microphone(&output, &queue)?)
            } else {
                None
            };
            for kind in [SCStreamOutputType::Screen, SCStreamOutputType::Audio] {
                if kind == SCStreamOutputType::Audio && !system {
                    continue;
                }
                stream
                    .addStreamOutput_type_sampleHandlerQueue_error(
                        ProtocolObject::from_ref(&*output),
                        kind,
                        Some(&queue),
                    )
                    .map_err(|e| format!("ScreenCaptureKit output: {e:?}"))?;
            }
            let (tx, rx) = mpsc::channel();
            let handler = RcBlock::new(move |e: *mut NSError| {
                let _ = tx.send(e.as_ref().map(|e| format!("ScreenCaptureKit: {e:?}")));
            });
            stream.startCaptureWithCompletionHandler(Some(&handler));
            let mut cap = Self {
                stream,
                output,
                mic,
                area,
                scale: scale as f32,
                pixels: vec![],
                mode: s.audio,
                bounds,
                origin: (rect.origin.x, rect.origin.y),
            };
            if let Some(e) = rx
                .recv_timeout(Duration::from_secs(8))
                .map_err(|_| "ScreenCaptureKit start timed out")?
            {
                return Err(e.into());
            }
            let start = Instant::now();
            while cap.update()? == 0 {
                if start.elapsed() > Duration::from_secs(5) {
                    return Err("No ScreenCaptureKit frames within five seconds".into());
                }
                thread::sleep(Duration::from_millis(5))
            }
            Ok(cap)
        }
    }
    pub fn update(&mut self) -> Res<u64> {
        let mut data = self.output.ivars().data.lock().unwrap();
        if let Some(e) = data.error.take() {
            return Err(e.into());
        }
        if let Some(frame) = data.latest.take() {
            self.pixels = frame
        }
        Ok(std::mem::take(&mut data.frames))
    }
    pub fn pointer(&self) -> Res<Option<(i32, i32, bool)>> {
        let event = CGEvent::new(None).ok_or("Cannot query mouse location")?;
        let p = CGEvent::location(Some(&event));
        let pressed = [CGMouseButton::Left, CGMouseButton::Right]
            .iter()
            .any(|&b| CGEventSource::button_state(CGEventSourceStateID::CombinedSessionState, b));
        Ok(Some((
            self.bounds.x + ((p.x - self.origin.0) * self.scale as f64).round() as i32,
            self.bounds.y + ((p.y - self.origin.1) * self.scale as f64).round() as i32,
            pressed,
        )))
    }
    pub fn start_audio(&mut self) -> Res<()> {
        if let Some(mic) = &self.mic {
            unsafe {
                mic.startRunning();
                if !mic.isRunning() {
                    return Err(format!("Microphone failed to start. {MIC}").into());
                }
            }
        }
        for q in &mut self.output.ivars().data.lock().unwrap().tracks {
            q.clear()
        }
        Ok(())
    }
    pub fn audio(&self, n: usize) -> Res<Option<Vec<i16>>> {
        if self.mode == 0 {
            return Ok(None);
        }
        let mut data = self.output.ivars().data.lock().unwrap();
        let mut out = vec![0; n * 2];
        for (i, q) in data.tracks.iter_mut().enumerate() {
            if self.mode & (1 << i) != 0 {
                for v in &mut out {
                    *v += q.pop_front().unwrap_or_default() / self.mode.count_ones() as i16
                }
            }
        }
        Ok(Some(out))
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        unsafe {
            self.stream.stopCaptureWithCompletionHandler(None);
            if let Some(session) = &self.mic {
                session.stopRunning()
            }
        }
    }
}
