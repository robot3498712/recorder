use super::*;
use ashpd::desktop::{
    PersistMode, Session,
    screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType},
};
use gstreamer::{self as gst, ClockTime, MessageType, MessageView, prelude::*};
use gstreamer_app::{AppSink, AppSrc};
use std::{
    collections::VecDeque,
    io::Write,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::fs::OpenOptionsExt,
    },
    thread,
    time::Duration,
};
use x11rb::{
    connection::Connection,
    protocol::{randr::ConnectionExt as _, xproto::ConnectionExt as _},
    rust_connection::RustConnection,
};

pub(super) fn wayland() -> bool {
    match env::var("XDG_SESSION_TYPE").as_deref() {
        Ok("wayland") => true,
        Ok("x11") => false,
        _ => env::var_os("WAYLAND_DISPLAY").is_some(),
    }
}
struct Portal {
    session: Session<Screencast>,
    fd: OwnedFd,
    node: u32,
}
impl Portal {
    async fn open(cursor: usize) -> Res<Self> {
        let proxy = Screencast::new().await?;
        let session = proxy.create_session(Default::default()).await?;
        let dir = config()?;
        fs::create_dir_all(&dir)?;
        let path = dir.join("screencast-token");
        let token = fs::read_to_string(&path).ok();
        let mut options = SelectSourcesOptions::default()
            .set_sources(SourceType::MONITOR)
            .set_multiple(false)
            .set_cursor_mode(if cursor == 3 {
                CursorMode::HIDDEN
            } else {
                CursorMode::EMBEDDED
            });
        if proxy.version() >= 4 {
            options = options
                .set_persist_mode(PersistMode::ExplicitlyRevoked)
                .set_restore_token(token.as_deref());
        }
        proxy.select_sources(&session, options).await?.response()?;
        let result = proxy
            .start(&session, None, Default::default())
            .await?
            .response()?;
        let node = result
            .streams()
            .first()
            .ok_or("No monitor shared")?
            .pipe_wire_node_id();
        if let Some(t) = result.restore_token() {
            fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(path)?
                .write_all(t.as_bytes())?;
        }
        let fd = proxy
            .open_pipe_wire_remote(&session, Default::default())
            .await?;
        Ok(Self { session, fd, node })
    }
}
impl Drop for Portal {
    fn drop(&mut self) {
        let _ = pollster::block_on(self.session.close());
    }
}

struct Graph(gst::Pipeline);
impl Graph {
    fn parse(desc: &str) -> Res<Self> {
        let graph = gst::parse::launch(desc).map_err(|e| {
            format!("GStreamer: {e}. Check plugins-base/good/bad/ugly, libav, pulseaudio and pipewire packages.")
        })?;
        Ok(Self(
            graph
                .downcast()
                .map_err(|_| "Expected a GStreamer pipeline")?,
        ))
    }
    fn get(&self, name: &str) -> Res<gst::Element> {
        self.0
            .by_name(name)
            .ok_or_else(|| format!("Missing element {name}").into())
    }
    fn play(&self) -> Res<()> {
        if self.0.set_state(gst::State::Playing).is_err() {
            self.wait(0)?;
            return Err("GStreamer could not start the pipeline".into());
        }
        Ok(())
    }
    fn wait(&self, seconds: u64) -> Res<()> {
        let bus = gst::prelude::ElementExt::bus(&self.0).ok_or("No GStreamer bus")?;
        let types = [MessageType::Error, MessageType::Eos];
        let msg = if seconds == 0 {
            bus.pop_filtered(&types)
        } else {
            bus.timed_pop_filtered(ClockTime::from_seconds(seconds), &types)
        };
        match msg.as_ref().map(|m| m.view()) {
            Some(MessageView::Error(e)) => Err(format!("GStreamer: {}", e.error()).into()),
            Some(MessageView::Eos(_)) if seconds > 0 => Ok(()),
            Some(_) => Err("Capture stream ended unexpectedly".into()),
            None if seconds == 0 => Ok(()),
            None => Err("GStreamer timed out draining encoder".into()),
        }
    }
}
impl Drop for Graph {
    fn drop(&mut self) {
        let _ = self.0.set_state(gst::State::Null);
    }
}
struct Input {
    graph: Graph,
    sink: AppSink,
}
impl Input {
    fn new(desc: &str, limit: u32) -> Res<Self> {
        let graph = Graph::parse(&format!(
            "{desc} ! appsink name=frames sync=false max-buffers={limit} drop=true"
        ))?;
        let sink = graph
            .get("frames")?
            .downcast()
            .map_err(|_| "Expected appsink")?;
        graph.play()?;
        Ok(Self { graph, sink })
    }
    fn sample(&self, seconds: u64) -> Res<Option<gst::Sample>> {
        self.graph.wait(0)?;
        let sample = self.sink.try_pull_sample(ClockTime::from_seconds(seconds));
        if sample.is_none() {
            self.graph.wait(0)?;
        }
        Ok(sample)
    }
}
struct Sound {
    input: Input,
    samples: VecDeque<i16>,
}
impl Sound {
    fn read(&mut self) -> Res<()> {
        while let Some(sample) = self.input.sample(0)? {
            let data = sample
                .buffer()
                .ok_or("No PulseAudio buffer")?
                .map_readable()?;
            self.samples.extend(
                data.as_slice()
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|p| i16::from_le_bytes(*p)),
            );
        }
        Ok(())
    }
}

pub(super) struct Capture {
    pub area: Area,
    pub scale: f32,
    pub pixels: Vec<u8>,
    input: Input,
    _portal: Option<Portal>,
    x: Option<(RustConnection, u32)>,
    crop: Area,
    dimensions: (i32, i32),
    mode: usize,
    sound: Vec<Sound>,
}
fn dimensions(sample: &gst::Sample) -> Res<(i32, i32)> {
    let caps = sample
        .caps()
        .and_then(|c| c.structure(0))
        .ok_or("Missing video format")?;
    Ok((caps.get("width")?, caps.get("height")?))
}
impl Capture {
    pub fn new(target: Target, s: &Settings) -> Res<Self> {
        gst::init()?;
        let mut portal = None;
        let mut x = None;
        let mut region = None;
        let src = if wayland() {
            let p = pollster::block_on(Portal::open(s.cursor)).map_err(|e| {
                format!("Wayland ScreenCast portal: {e}. Check xdg-desktop-portal and the compositor backend.")
            })?;
            let src = format!(
                "pipewiresrc fd={} path={} do-timestamp=true",
                p.fd.as_raw_fd(),
                p.node
            );
            portal = Some(p);
            src
        } else {
            let (conn, index) = x11rb::connect(None).map_err(|e| {
                format!("Cannot connect to X11 ({e}). Check DISPLAY or WAYLAND_DISPLAY.")
            })?;
            let screen = &conn.setup().roots[index];
            let root = screen.root;
            let desktop = Area::new(
                0,
                0,
                screen.width_in_pixels.into(),
                screen.height_in_pixels.into(),
            );
            let mut monitors = Vec::new();
            if let Ok(cookie) = conn.randr_get_monitors(root, true)
                && let Ok(reply) = cookie.reply()
            {
                for m in reply.monitors {
                    let a = Area::new(m.x.into(), m.y.into(), m.width.into(), m.height.into());
                    if m.primary {
                        monitors.insert(0, a)
                    } else {
                        monitors.push(a)
                    }
                }
            }
            if monitors.is_empty() {
                monitors.push(desktop)
            }
            let a = if let Some(a) = target.area.or(target.monitor) {
                monitors
                    .iter()
                    .filter_map(|m| a.clip(*m))
                    .max_by_key(|r| r.w as i64 * r.h as i64)
                    .ok_or("Area outside X11 displays")?
            } else {
                monitors[0]
            }
            .even();
            region = Some(a);
            x = Some((conn, root));
            format!(
                "ximagesrc use-damage=false show-pointer=false startx={} starty={} endx={} endy={} ! video/x-raw,framerate={}/1",
                a.x,
                a.y,
                a.right() - 1,
                a.bottom() - 1,
                s.fps
            )
        };
        let input = Input::new(
            &format!("{src} ! videoconvert ! video/x-raw,format=BGRA"),
            1,
        )?;
        let first = input
            .sample(8)?
            .ok_or("No desktop frames. Check ximagesrc or gstreamer1.0-pipewire.")?;
        let dimensions = dimensions(&first)?;
        let bounds = Area::new(0, 0, dimensions.0, dimensions.1);
        let area = match region {
            Some(a) if (a.w, a.h) == dimensions => a,
            Some(_) => return Err("Unexpected ximagesrc region dimensions".into()),
            None => target
                .area
                .unwrap_or(bounds)
                .clip(bounds)
                .ok_or("Area outside shared monitor")?
                .even(),
        };
        let crop = if region.is_some() {
            Area::new(0, 0, area.w, area.h)
        } else {
            area
        };
        let mut cap = Self {
            area,
            scale: target.scale,
            pixels: vec![0; 4 * area.w as usize * area.h as usize],
            input,
            _portal: portal,
            x,
            crop,
            dimensions,
            mode: s.audio,
            sound: vec![],
        };
        cap.copy(&first)?;
        Ok(cap)
    }
    fn copy(&mut self, sample: &gst::Sample) -> Res<()> {
        if dimensions(sample)? != self.dimensions {
            return Err("Display resolution changed".into());
        }
        let map = sample
            .buffer()
            .ok_or("Missing desktop pixels")?
            .map_readable()?;
        let stride = self.dimensions.0 as usize * 4;
        let a = self.crop;
        for (y, row) in self.pixels.chunks_exact_mut(a.w as usize * 4).enumerate() {
            let offset = (a.y as usize + y) * stride + 4 * a.x as usize;
            row.copy_from_slice(
                map.as_slice()
                    .get(offset..offset + row.len())
                    .ok_or("Short desktop buffer")?,
            );
        }
        Ok(())
    }
    pub fn update(&mut self) -> Res<u64> {
        if let Some(sample) = self.input.sample(0)? {
            self.copy(&sample)?;
            Ok(1)
        } else {
            Ok(0)
        }
    }
    pub fn pointer(&self) -> Res<Option<(i32, i32, bool)>> {
        let Some((conn, root)) = &self.x else {
            return Ok(None);
        };
        let p = conn.query_pointer(*root)?.reply()?;
        Ok(Some((
            p.root_x.into(),
            p.root_y.into(),
            u16::from(p.mask) & 0x500 != 0,
        )))
    }
    pub fn start_audio(&mut self) -> Res<()> {
        for (mask, device) in [(1, "device=@DEFAULT_MONITOR@"), (2, "")] {
            if self.mode & mask != 0 {
                let input = Input::new(
                    &format!(
                        "pulsesrc {device} buffer-time=40000 latency-time=10000 ! audioconvert ! audioresample ! audio/x-raw,format=S16LE,rate=48000,channels=2,layout=interleaved"
                    ),
                    100,
                )?;
                self.sound.push(Sound {
                    input,
                    samples: VecDeque::new(),
                });
            }
        }
        // Start the recording clock only once every device delivers sound.
        for sound in &mut self.sound {
            sound.input.sample(3)?;
        }
        for sound in &mut self.sound {
            sound.read()?;
            sound.samples.clear();
        }
        Ok(())
    }
    pub fn audio(&mut self, n: usize) -> Res<Option<Vec<i16>>> {
        if self.sound.is_empty() {
            return Ok(None);
        }
        let mut mixed = vec![0i16; n * 2];
        let divisor = self.sound.len() as i16;
        for sound in &mut self.sound {
            sound.read()?;
            for v in &mut mixed {
                *v += sound.samples.pop_front().unwrap_or_default() / divisor
            }
        }
        Ok(Some(mixed))
    }
}

pub(super) struct Writer {
    graph: Graph,
    video: AppSrc,
    audio: Option<AppSrc>,
    pub encoder: String,
}
fn encoder(s: &Settings, a: Area) -> Res<(String, String)> {
    let kb = s.bitrate(a) / 1000;
    let quality = match s.level() {
        90 => 16,
        80 => 20,
        _ => 25,
    };
    let mut errors = vec![];
    for (name, options, format) in [
        (
            "nvh264enc",
            format!("rc-mode=constqp qp-const={quality}"),
            "NV12",
        ),
        (
            "vah264enc",
            format!("rate-control=cqp qpi={quality} qpp={quality} qpb={quality}"),
            "NV12",
        ),
        (
            "vaapih264enc",
            format!("rate-control=cqp init-qp={quality}"),
            "NV12",
        ),
        (
            "qsvh264enc",
            format!("rate-control=cqp qpi={quality} qpp={quality} qpb={quality}"),
            "NV12",
        ),
        (
            "x264enc",
            format!(
                "pass=qual quantizer={quality} speed-preset=veryfast tune=zerolatency key-int-max={} option-string=aq-mode=2",
                s.fps * 2
            ),
            "I420",
        ),
        (
            "openh264enc",
            format!(
                "bitrate={} rate-control=quality qp-min={} qp-max={}",
                s.bitrate(a),
                quality - 5,
                quality + 5
            ),
            "I420",
        ),
    ] {
        if gst::ElementFactory::find(name).is_none() {
            continue;
        }
        // Driver-specific properties and profiles vary across GStreamer versions.
        // Probe the complete conversion and encoding path through EOS at the actual size.
        let high = " ! video/x-h264,profile=high";
        let mut probes = vec![(options.clone(), high)];
        if format == "NV12" {
            probes.push((format!("bitrate={kb}"), high));
        } else if name == "openh264enc" {
            probes.push((options, ""));
        }
        for (settings, profile) in probes {
            let chain = format!(
                "videoconvert ! video/x-raw,format={format},colorimetry=bt709 ! {name} {settings}{profile} ! h264parse ! video/x-h264,stream-format=avc,alignment=au"
            );
            let probe = format!(
                "videotestsrc num-buffers=3 ! video/x-raw,format=BGRA,width={},height={},framerate={}/1 ! {chain} ! fakesink sync=false",
                a.w, a.h, s.fps
            );
            match Graph::parse(&probe).and_then(|g| {
                g.play()?;
                g.wait(5)
            }) {
                Ok(()) => return Ok((name.into(), chain)),
                Err(e) => errors.push(format!("{name}: {e}")),
            }
        }
    }
    Err(format!("No working H.264 encoder. Install gstreamer1.0-plugins-ugly (x264enc) and -bad (h264parse, openh264enc). {}",errors.join(", ")).into())
}
impl Writer {
    pub fn new(path: &Path, s: &Settings, a: Area) -> Res<Self> {
        let (encoder, chain) = encoder(s, a)?;
        let audio = if s.audio == 0 {
            String::new()
        } else {
            let aac = ["avenc_aac", "fdkaacenc", "voaacenc"]
                .into_iter()
                .find(|name| gst::ElementFactory::find(name).is_some())
                .ok_or("Install gstreamer1.0-libav (avenc_aac) for AAC audio")?;
            format!(
                "appsrc name=sound format=time caps=\"audio/x-raw,format=S16LE,layout=interleaved,channels=2,rate=48000\" ! audioconvert ! {aac} bitrate=192000 ! aacparse ! queue ! mux."
            )
        };
        let graph = Graph::parse(&format!(
            "appsrc name=video format=time caps=\"video/x-raw,format=BGRA,width={},height={},framerate={}/1\" ! {chain} ! queue ! mux. mp4mux name=mux ! filesink name=file {audio}",
            a.w, a.h, s.fps
        ))?;
        graph
            .get("file")?
            .set_property("location", path.to_str().ok_or("Output path is not UTF-8")?);
        let video = graph
            .get("video")?
            .downcast()
            .map_err(|_| "Expected video appsrc")?;
        let audio = if s.audio != 0 {
            Some(
                graph
                    .get("sound")?
                    .downcast()
                    .map_err(|_| "Expected audio appsrc")?,
            )
        } else {
            None
        };
        graph.play()?;
        Ok(Self {
            graph,
            video,
            audio,
            encoder,
        })
    }
    fn push(&self, src: &AppSrc, bytes: Vec<u8>, start: u64, end: u64) -> Res<()> {
        let wait = Instant::now();
        while src.current_level_bytes() > 64 * 1024 * 1024 {
            self.graph.wait(0)?;
            if wait.elapsed() > Duration::from_secs(8) {
                return Err("Encoder stopped consuming buffers".into());
            }
            thread::sleep(Duration::from_millis(2))
        }
        self.graph.wait(0)?;
        let mut buf = gst::Buffer::from_mut_slice(bytes);
        buf.make_mut().set_pts(ClockTime::from_nseconds(start));
        buf.make_mut()
            .set_duration(ClockTime::from_nseconds(end - start));
        src.push_buffer(buf)?;
        Ok(())
    }
    pub fn video(&self, pixels: &[u8], start: i64, end: i64) -> Res<()> {
        self.push(
            &self.video,
            pixels.to_vec(),
            start as u64 * 100,
            end as u64 * 100,
        )
    }
    pub fn audio(&self, pcm: &[i16], start: u64) -> Res<()> {
        let ns = |v: u64| v * 1_000_000_000 / 48000;
        self.push(
            self.audio.as_ref().ok_or("Missing audio input")?,
            pcm.iter().flat_map(|x| x.to_le_bytes()).collect(),
            ns(start),
            ns(start + pcm.len() as u64 / 2),
        )
    }
    pub fn finish(&self) -> Res<()> {
        self.video.end_of_stream()?;
        if let Some(src) = &self.audio {
            src.end_of_stream()?;
        }
        self.graph.wait(30)
    }
}
