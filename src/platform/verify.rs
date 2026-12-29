use super::*;
#[test]
#[ignore = "uses the local GPU, Media Foundation and ffprobe"]
fn synthetic_mp4() -> Res<()> {
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED)?;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?
    }
    let _rt = Runtime;
    for (fps, w, h, hw) in [
        (30, 1920, 1080, true),
        (60, 1920, 1080, true),
        (60, 853, 481, true),
        (30, 640, 360, false),
    ] {
        let path =
            std::env::temp_dir().join(format!("synthetic-{}-{fps}-{w}.mp4", std::process::id()));
        fs::File::create_new(&path)?;
        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = fs::remove_file(&self.0);
            }
        }
        let _tmp = Temp(path.clone());
        let a = Area::new(0, 0, w, h).even();
        let mut s = Settings::new(PathBuf::new());
        let moving = w == 1920 && fps == 60;
        s.audio = usize::from(!moving);
        s.cursor = if moving { 2 } else { 3 };
        s.fps = fps;
        let g = gpu::Gpu::new(HMONITOR::default(), a, a, &s)?;
        let writer = sink::Sink::new(&path, &s, a, &g.dev, hw)?;
        println!("{}x{} @ {fps} {}", a.w, a.h, writer.encoder);
        let last = g.convert(None)?;
        writer.frame(&last, 0, ticks(1, fps))?;
        if moving {
            for i in 1..fps as u64 {
                let frame = g.convert(Some((i as i32 * 28, 120, i % 10 < 3)))?;
                writer.frame(&frame, ticks(i, fps), ticks(i + 1, fps))?;
            }
            writer.finish()?;
            drop(writer);
        } else {
            let mut pipe = Pipeline {
                gpu: &g,
                writer,
                sound: audio::Mixer::new(0)?,
                last,
                cursor: None,
            };
            let stats = engine::pace(&mut pipe, fps, Some(1), &AtomicBool::new(false), None)?;
            println!(
                "encoded={} repeated={} dropped={}",
                stats.encoded, stats.repeated, stats.dropped
            );
            assert_eq!(stats.repeated, fps as u64 - 1);
            pipe.writer.finish()?;
            drop(pipe);
        }
        let out=std::process::Command::new(r"C:\Portable\ffmpeg\bin\ffprobe.exe").args(["-v","error","-show_entries","stream=codec_name,profile,width,height,r_frame_rate,avg_frame_rate,duration,nb_frames,color_range,color_space,color_transfer,color_primaries,sample_rate,channels","-of","compact"]).arg(&path).output()?;
        let info = String::from_utf8_lossy(&out.stdout);
        println!("{info}");
        assert!(out.status.success());
        assert_eq!(info.contains("codec_name=aac"), !moving);
        if !moving {
            assert!(info.contains("sample_rate=48000|channels=2"));
        }
        for token in [
            "codec_name=h264",
            "profile=High",
            "color_range=tv",
            "color_space=bt709",
            "duration=1.000000",
            &format!("avg_frame_rate={fps}/1"),
            &format!("width={}", a.w),
            &format!("height={}", a.h),
            &format!("r_frame_rate={fps}/1"),
            &format!("nb_frames={fps}"),
        ] {
            assert!(info.contains(token), "{token}")
        }
    }
    Ok(())
}
#[test]
#[ignore = "opens the default loopback and microphone devices briefly without writing any audio"]
fn devices() -> Res<()> {
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED)?;
    }
    for mode in [1, 2] {
        let mut mixer = audio::Mixer::new(mode)?;
        mixer.start()?;
        thread::sleep(Duration::from_millis(150));
        drop(mixer);
        println!("{} opened and started", AUDIO[mode]);
    }
    unsafe {
        RoUninitialize();
    }
    Ok(())
}
