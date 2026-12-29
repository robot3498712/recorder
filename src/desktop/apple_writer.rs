use super::*;

// AVAssetWriter requires an absent destination. Keep the final name reserved until the
// movie has been closed, and place the temporary movie on the same filesystem.
pub(in crate::platform) struct Writer {
    writer: Retained<AVAssetWriter>,
    video: Retained<AVAssetWriterInput>,
    adaptor: Retained<AVAssetWriterInputPixelBufferAdaptor>,
    audio: Option<Retained<AVAssetWriterInput>>,
    format: Option<CFRetained<CMAudioFormatDescription>>,
    path: PathBuf,
    temp: PathBuf,
    area: Area,
    end: i64,
    pub encoder: String,
}

fn input(
    writer: &AVAssetWriter,
    media: &NSString,
    settings: &Dict,
) -> Res<Retained<AVAssetWriterInput>> {
    unsafe {
        let input =
            AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(media, Some(settings));
        input.setExpectsMediaDataInRealTime(true);
        if !writer.canAddInput(&input) {
            return Err("AVAssetWriter rejected media settings".into());
        }
        writer.addInput(&input);
        Ok(input)
    }
}
fn pcm_format() -> Res<CFRetained<CMAudioFormatDescription>> {
    let mut spec = AudioStreamBasicDescription {
        mSampleRate: 48000.,
        mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked,
        mBytesPerPacket: 4,
        mFramesPerPacket: 1,
        mBytesPerFrame: 4,
        mChannelsPerFrame: 2,
        mBitsPerChannel: 16,
        mReserved: 0,
    };
    let mut desc = ptr::null();
    unsafe {
        check(CMAudioFormatDescriptionCreate(
            None,
            NonNull::from(&mut spec),
            0,
            ptr::null(),
            0,
            ptr::null(),
            None,
            NonNull::from(&mut desc),
        ))?;
        Ok(CFRetained::from_raw(
            NonNull::new(desc.cast_mut()).ok_or("Missing PCM format")?,
        ))
    }
}
impl Writer {
    pub fn new(path: &Path, s: &Settings, area: Area) -> Res<Self> {
        let temp = path.with_extension(format!("{}.partial.mp4", std::process::id()));
        if temp.try_exists()? {
            return Err("Temporary MP4 already exists".into());
        }
        unsafe {
            let url = NSURL::fileURLWithPath(&NSString::from_str(
                temp.to_str().ok_or("Output path is not UTF-8")?,
            ));
            let writer =
                AVAssetWriter::assetWriterWithURL_fileType_error(&url, AVFileTypeMPEG4.unwrap())
                    .map_err(|e| format!("AVAssetWriter: {e:?}"))?;
            let color = Dict::from_slices(
                &[
                    AVVideoColorPrimariesKey.unwrap(),
                    AVVideoTransferFunctionKey.unwrap(),
                    AVVideoYCbCrMatrixKey.unwrap(),
                ],
                &[
                    AVVideoColorPrimaries_ITU_R_709_2.unwrap(),
                    AVVideoTransferFunction_ITU_R_709_2.unwrap(),
                    AVVideoYCbCrMatrix_ITU_R_709_2.unwrap(),
                ],
            );
            let compression = Dict::from_slices(
                &[
                    AVVideoAverageBitRateKey.unwrap(),
                    AVVideoProfileLevelKey.unwrap(),
                    AVVideoExpectedSourceFrameRateKey.unwrap(),
                    AVVideoAllowFrameReorderingKey.unwrap(),
                ],
                &[
                    &NSNumber::new_u32(s.bitrate(area)),
                    AVVideoProfileLevelH264HighAutoLevel.unwrap(),
                    &NSNumber::new_u32(s.fps),
                    &NSNumber::new_bool(false),
                ],
            );
            let settings = Dict::from_slices(
                &[
                    AVVideoCodecKey.unwrap(),
                    AVVideoWidthKey.unwrap(),
                    AVVideoHeightKey.unwrap(),
                    AVVideoCompressionPropertiesKey.unwrap(),
                    AVVideoColorPropertiesKey.unwrap(),
                ],
                &[
                    AVVideoCodecTypeH264.unwrap(),
                    &NSNumber::new_i32(area.w),
                    &NSNumber::new_i32(area.h),
                    &compression,
                    &color,
                ],
            );
            let video = input(&writer, AVMediaTypeVideo.unwrap(), &settings)?;
            // An integral number of ticks per frame at every supported frame rate.
            video.setMediaTimeScale(600);
            let adaptor=AVAssetWriterInputPixelBufferAdaptor::assetWriterInputPixelBufferAdaptorWithAssetWriterInput_sourcePixelBufferAttributes(&video,None);
            let (audio, format) = if s.audio == 0 {
                (None, None)
            } else {
                let settings = Dict::from_slices(
                    &[
                        AVFormatIDKey.unwrap(),
                        AVSampleRateKey.unwrap(),
                        AVNumberOfChannelsKey.unwrap(),
                        AVEncoderBitRateKey.unwrap(),
                    ],
                    &[
                        &NSNumber::new_u32(kAudioFormatMPEG4AAC),
                        &NSNumber::new_i32(48000),
                        &NSNumber::new_i32(2),
                        &NSNumber::new_i32(192000),
                    ],
                );
                (
                    Some(input(&writer, AVMediaTypeAudio.unwrap(), &settings)?),
                    Some(pcm_format()?),
                )
            };
            if !writer.startWriting() {
                return Err(format!("Starting MP4: {:?}", writer.error()).into());
            }
            writer.startSessionAtSourceTime(CMTime::new(0, 1));
            Ok(Self {
                writer,
                video,
                adaptor,
                audio,
                format,
                area,
                path: path.into(),
                temp,
                end: 0,
                encoder: format!("VideoToolbox H.264 High (level {})", s.level()),
            })
        }
    }
    fn ready(&self, input: &AVAssetWriterInput) -> Res<()> {
        let start = Instant::now();
        unsafe {
            while !input.isReadyForMoreMediaData() {
                if self.writer.status() != AVAssetWriterStatus::Writing
                    || start.elapsed() > Duration::from_secs(8)
                {
                    return Err(format!("AVAssetWriter stalled: {:?}", self.writer.error()).into());
                }
                thread::sleep(Duration::from_millis(2))
            }
        }
        Ok(())
    }
    pub fn video(&mut self, bytes: &[u8], start: i64, end: i64) -> Res<()> {
        self.ready(&self.video)?;
        let (w, h) = (self.area.w as usize, self.area.h as usize);
        if bytes.len() != w * h * 4 {
            return Err("Unexpected pixel buffer size".into());
        }
        unsafe {
            let mut raw = ptr::null_mut();
            check(CVPixelBufferCreate(
                None,
                w,
                h,
                kCVPixelFormatType_32BGRA,
                None,
                NonNull::from(&mut raw),
            ))?;
            let pixel =
                CFRetained::from_raw(NonNull::new(raw).ok_or("Cannot allocate pixel buffer")?);
            let flags = CVPixelBufferLockFlags(0);
            check(CVPixelBufferLockBaseAddress(&pixel, flags))?;
            let dst = CVPixelBufferGetBaseAddress(&pixel).cast::<u8>();
            let stride = CVPixelBufferGetBytesPerRow(&pixel);
            let valid = !dst.is_null() && stride >= 4 * w;
            if valid {
                for (y, row) in bytes.chunks_exact(4 * w).enumerate() {
                    ptr::copy_nonoverlapping(row.as_ptr(), dst.add(stride * y), row.len())
                }
            }
            check(CVPixelBufferUnlockBaseAddress(&pixel, flags))?;
            if !valid
                || !self
                    .adaptor
                    .appendPixelBuffer_withPresentationTime(&pixel, CMTime::new(start, 10_000_000))
            {
                return Err(format!("Encoding video: {:?}", self.writer.error()).into());
            }
        }
        self.end = end;
        Ok(())
    }
    pub fn audio(&self, pcm: &[i16], start: u64) -> Res<()> {
        let input = self.audio.as_ref().ok_or("Missing audio input")?;
        self.ready(input)?;
        let len = std::mem::size_of_val(pcm);
        unsafe {
            let mut raw = ptr::null_mut();
            check(CMBlockBuffer::create_with_memory_block(
                None,
                ptr::null_mut(),
                len,
                None,
                ptr::null(),
                0,
                len,
                0,
                NonNull::from(&mut raw),
            ))?;
            let block = CFRetained::from_raw(NonNull::new(raw).ok_or("Missing PCM block")?);
            check(CMBlockBuffer::replace_data_bytes(
                NonNull::from(&pcm[0]).cast(),
                &block,
                0,
                len,
            ))?;
            let timing = CMSampleTimingInfo {
                duration: CMTime::new(1, 48000),
                presentationTimeStamp: CMTime::new(start as i64, 48000),
                decodeTimeStamp: kCMTimeInvalid,
            };
            let mut raw = ptr::null_mut();
            check(CMSampleBuffer::create_ready(
                None,
                Some(&block),
                self.format.as_deref(),
                (len / 4) as _,
                1,
                &timing,
                1,
                &4usize,
                NonNull::from(&mut raw),
            ))?;
            let sample = CFRetained::from_raw(NonNull::new(raw).ok_or("Missing PCM sample")?);
            if !input.appendSampleBuffer(&sample) {
                return Err(format!("Encoding audio: {:?}", self.writer.error()).into());
            }
        }
        Ok(())
    }
    pub fn finish(&self) -> Res<()> {
        unsafe {
            self.writer
                .endSessionAtSourceTime(CMTime::new(self.end, 10_000_000));
            self.video.markAsFinished();
            if let Some(audio) = &self.audio {
                audio.markAsFinished()
            }
            let (tx, rx) = mpsc::channel();
            let handler = RcBlock::new(move || {
                let _ = tx.send(());
            });
            self.writer.finishWritingWithCompletionHandler(&handler);
            rx.recv_timeout(Duration::from_secs(30))
                .map_err(|_| "Finalizing MP4 timed out")?;
            if self.writer.status() != AVAssetWriterStatus::Completed {
                return Err(format!("Finalizing MP4: {:?}", self.writer.error()).into());
            }
        }
        fs::rename(&self.temp, &self.path)?;
        Ok(())
    }
}
