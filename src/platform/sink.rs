use super::*;
use windows::{
    Win32::{Graphics::Direct3D11::*, Media::MediaFoundation::*},
    core::{HSTRING, Interface, Result},
};
pub struct Sink {
    writer: IMFSinkWriter,
    v: u32,
    a: Option<u32>,
    gpu: bool,
    pub encoder: String,
}
fn pair(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}
fn video(s: &Settings, a: Area, encode: bool) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(
            &MF_MT_SUBTYPE,
            if encode {
                &MFVideoFormat_H264
            } else {
                &MFVideoFormat_NV12
            },
        )?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pair(a.w as _, a.h as _))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pair(s.fps, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        for (k, v) in [
            (MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0),
            (MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0),
            (MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0),
            (MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0),
            (MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0),
        ] {
            t.SetUINT32(&k, v as _)?
        }
        if encode {
            t.SetUINT32(&MF_MT_AVG_BITRATE, s.bitrate(a))?;
            t.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as _)?
        }
        Ok(t)
    }
}
fn quality(s: &Settings) -> Result<IMFAttributes> {
    unsafe {
        let mut attr = None;
        MFCreateAttributes(&mut attr, 3)?;
        let attr = attr.unwrap();
        attr.SetUINT32(
            &CODECAPI_AVEncCommonRateControlMode,
            eAVEncCommonRateControlMode_Quality.0 as _,
        )?;
        attr.SetUINT32(&CODECAPI_AVEncCommonQuality, s.level())?;
        attr.SetUINT32(&CODECAPI_AVEncMPVGOPSize, s.fps * 2)?;
        Ok(attr)
    }
}
fn audio(encode: bool) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(
            &MF_MT_SUBTYPE,
            if encode {
                &MFAudioFormat_AAC
            } else {
                &MFAudioFormat_PCM
            },
        )?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48000)?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        t.SetUINT32(
            &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
            if encode { 24000 } else { 192000 },
        )?;
        if !encode {
            t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?
        }
        Ok(t)
    }
}
fn buffer(bytes: &[u8]) -> Result<IMFMediaBuffer> {
    unsafe {
        let b = MFCreateMemoryBuffer(bytes.len() as _)?;
        let mut ptr = std::ptr::null_mut();
        b.Lock(&mut ptr, None, None)?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        b.Unlock()?;
        b.SetCurrentLength(bytes.len() as _)?;
        Ok(b)
    }
}
impl Sink {
    pub fn has_audio(&self) -> bool {
        self.a.is_some()
    }
    pub fn new(path: &Path, s: &Settings, a: Area, dev: &ID3D11Device, gpu: bool) -> Result<Self> {
        unsafe {
            let mut attr = None;
            MFCreateAttributes(&mut attr, 3)?;
            let attr = attr.unwrap();
            attr.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, gpu as _)?;
            if gpu {
                let mut manager = None;
                let mut token = 0;
                MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
                let manager = manager.unwrap();
                manager.ResetDevice(dev, token)?;
                attr.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &manager)?
            }
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &attr)?;
            let v = writer.AddStream(&video(s, a, true)?)?;
            let audio_id = if s.audio != 0 {
                Some(writer.AddStream(&audio(true)?)?)
            } else {
                None
            };
            // Quality mode keeps still screens small. Drivers without it use the plain bitrate.
            let input = video(s, a, false)?;
            if quality(s)
                .and_then(|q| writer.SetInputMediaType(v, &input, &q))
                .is_err()
            {
                writer.SetInputMediaType(v, &input, None)?
            }
            if let Some(i) = audio_id {
                writer.SetInputMediaType(i, &audio(false)?, None)?
            }
            writer.BeginWriting()?;
            let mut encoder = if gpu {
                "H.264 (D3D11, hardware status unknown)"
            } else {
                "H.264 software"
            };
            if let Ok(ex) = writer.cast::<IMFSinkWriterEx>() {
                for i in 0..8 {
                    let mut transform = None;
                    let mut category = Default::default();
                    if ex
                        .GetTransformForStream(v, i, Some(&mut category), &mut transform)
                        .is_err()
                    {
                        break;
                    }
                    if category == MFT_CATEGORY_VIDEO_ENCODER
                        && let Some(t) = transform
                        && let Ok(attrs) = t.GetAttributes()
                    {
                        encoder = if attrs
                            .GetStringLength(&MFT_ENUM_HARDWARE_URL_Attribute)
                            .is_ok()
                            || attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0
                        {
                            "H.264 hardware"
                        } else {
                            "H.264 software"
                        };
                        break;
                    }
                }
            }
            Ok(Self {
                writer,
                v,
                a: audio_id,
                gpu,
                encoder: encoder.into(),
            })
        }
    }
    fn write(&self, id: u32, b: &IMFMediaBuffer, start: i64, end: i64) -> Result<()> {
        unsafe {
            let sample = MFCreateSample()?;
            sample.AddBuffer(b)?;
            sample.SetSampleTime(start)?;
            sample.SetSampleDuration(end - start)?;
            self.writer.WriteSample(id, &sample)
        }
    }
    pub fn frame(&self, t: &ID3D11Texture2D, start: i64, end: i64) -> Result<()> {
        unsafe {
            let mut b = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, t, 0, false)?;
            let flat = b.cast::<IMF2DBuffer>()?;
            let len = flat.GetContiguousLength()?;
            if self.gpu {
                b.SetCurrentLength(len)?
            } else {
                let mut data = vec![0; len as usize];
                flat.ContiguousCopyTo(&mut data)?;
                b = buffer(&data)?
            }
            self.write(self.v, &b, start, end)
        }
    }
    pub fn pcm(&self, data: &[i16], from: u64) -> Result<()> {
        let bytes = unsafe {
            std::slice::from_raw_parts(data.as_ptr().cast(), std::mem::size_of_val(data))
        };
        self.write(
            self.a.unwrap(),
            &buffer(bytes)?,
            ticks(from, 48000),
            ticks(from + data.len() as u64 / 2, 48000),
        )
    }
    pub fn finish(&self) -> Result<()> {
        unsafe { self.writer.Finalize() }
    }
}
