use super::*;
use crate::shapes;
use std::mem::ManuallyDrop;
use windows::core::{Interface, Result, factory};
use windows::{
    Graphics::{
        Capture::*,
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    },
    Win32::{
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, IDXGIDevice, IDXGISurface},
        },
        System::WinRT::{Direct3D11::*, Graphics::Capture::*},
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};
pub struct Gpu {
    pub dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    video: ID3D11VideoDevice,
    vc: ID3D11VideoContext1,
    vp: ID3D11VideoProcessor,
    en: ID3D11VideoProcessorEnumerator,
    input: ID3D11VideoProcessorInputView,
    base: ID3D11Texture2D,
    work: ID3D11Texture2D,
    capture: Option<(Direct3D11CaptureFramePool, GraphicsCaptureSession)>,
    area: Area,
    region: D3D11_BOX,
    pointer: Pointer,
    style: usize,
}
/// Blends the prerendered cursor images onto the frame with Direct2D.
struct Pointer {
    dc: ID2D1DeviceContext,
    lock: ID3D11Multithread,
    images: Vec<ID2D1Bitmap1>,
    half: i32,
}
impl Pointer {
    fn new(dev: &ID3D11Device, target: &ID3D11Texture2D, style: usize, scale: f32) -> Result<Self> {
        unsafe {
            let device = D2D1CreateDevice(&dev.cast::<IDXGIDevice>()?, None)?;
            let dc = device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let mut props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: 96.,
                dpiY: 96.,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let surface: IDXGISurface = target.cast()?;
            dc.SetTarget(&dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))?);
            props.pixelFormat.alphaMode = D2D1_ALPHA_MODE_PREMULTIPLIED;
            props.bitmapOptions = D2D1_BITMAP_OPTIONS_NONE;
            let half = (shapes::CURSOR_HALF * scale).ceil() as i32;
            let side = half as u32 * 2;
            let origin = half as f32 / scale;
            let mut images = vec![];
            if style < 3 {
                for pressed in [false, true] {
                    let shape = |x: f32, y: f32| shapes::cursor(x, y, style, pressed);
                    let pixels = shapes::raster(side, side, scale, (origin, origin), &shape);
                    let size = D2D_SIZE_U {
                        width: side,
                        height: side,
                    };
                    images.push(dc.CreateBitmap(
                        size,
                        Some(pixels.as_ptr().cast()),
                        side * 4,
                        &props,
                    )?)
                }
            }
            Ok(Self {
                dc,
                lock: dev.GetImmediateContext()?.cast()?,
                images,
                half,
            })
        }
    }
    fn draw(&self, x: i32, y: i32, pressed: bool) -> Result<()> {
        unsafe {
            let (l, t) = ((x - self.half) as f32, (y - self.half) as f32);
            let side = (self.half * 2) as f32;
            let place = D2D_RECT_F {
                left: l,
                top: t,
                right: l + side,
                bottom: t + side,
            };
            // The encoder shares this device, so keep the whole Direct2D batch together.
            self.lock.Enter();
            self.dc.BeginDraw();
            self.dc.DrawBitmap(
                &self.images[pressed as usize],
                Some(&place),
                1.,
                D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                None,
                None,
            );
            let result = self.dc.EndDraw(None, None);
            self.lock.Leave();
            result
        }
    }
}
fn texture(
    dev: &ID3D11Device,
    a: Area,
    format: DXGI_FORMAT,
    flags: u32,
) -> Result<ID3D11Texture2D> {
    unsafe {
        let mut t = None;
        dev.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: a.w as _,
                Height: a.h as _,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BindFlags: flags,
                ..Default::default()
            },
            None,
            Some(&mut t),
        )?;
        Ok(t.unwrap())
    }
}
impl Gpu {
    pub fn new(m: HMONITOR, b: Area, a: Area, s: &Settings) -> Result<Self> {
        unsafe {
            let (mut dev, mut ctx) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )?;
            let dev = dev.unwrap();
            let ctx = ctx.unwrap();
            let _ = ctx
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true);
            let capture = if m.is_invalid() {
                None
            } else {
                let dx: IDXGIDevice = dev.cast()?;
                let rt: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dx)?.cast()?;
                let item: GraphicsCaptureItem =
                    factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?
                        .CreateForMonitor(m)?;
                let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                    &rt,
                    DirectXPixelFormat::B8G8R8A8UIntNormalized,
                    3,
                    item.Size()?,
                )?;
                let session = pool.CreateCaptureSession(&item)?;
                session.SetIsCursorCaptureEnabled(false)?;
                let _ = session.SetIsBorderRequired(false);
                Some((pool, session))
            };
            let video: ID3D11VideoDevice = dev.cast()?;
            let vc: ID3D11VideoContext1 = ctx.cast()?;
            let rate = DXGI_RATIONAL {
                Numerator: s.fps,
                Denominator: 1,
            };
            let en = video.CreateVideoProcessorEnumerator(&D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: rate,
                OutputFrameRate: rate,
                InputWidth: a.w as _,
                InputHeight: a.h as _,
                OutputWidth: a.w as _,
                OutputHeight: a.h as _,
                Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
            })?;
            let vp = video.CreateVideoProcessor(&en, 0)?;
            vc.VideoProcessorSetStreamColorSpace1(&vp, 0, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
            vc.VideoProcessorSetOutputColorSpace1(&vp, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
            vc.VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
            let base = texture(&dev, a, DXGI_FORMAT_B8G8R8A8_UNORM, 0)?;
            let work = texture(
                &dev,
                a,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                D3D11_BIND_RENDER_TARGET.0 as _,
            )?;
            let mut input = None;
            video.CreateVideoProcessorInputView(
                &work,
                &en,
                &D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                },
                Some(&mut input),
            )?;
            let region = D3D11_BOX {
                left: (a.x - b.x) as _,
                top: (a.y - b.y) as _,
                right: (a.right() - b.x) as _,
                bottom: (a.bottom() - b.y) as _,
                front: 0,
                back: 1,
            };
            let (mut dpi, mut y) = (96, 96);
            let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dpi, &mut y);
            let pointer = Pointer::new(&dev, &work, s.cursor, dpi as f32 / 96.)?;
            if let Some((_, session)) = &capture {
                session.StartCapture()?;
            }
            Ok(Self {
                dev,
                ctx,
                video,
                vc,
                vp,
                en,
                input: input.unwrap(),
                base,
                work,
                capture,
                area: a,
                region,
                pointer,
                style: s.cursor,
            })
        }
    }
    pub fn grab(&self) -> Result<u64> {
        unsafe {
            let Some((pool, _)) = &self.capture else {
                return Ok(0);
            };
            let mut n = 0;
            for _ in 0..3 {
                let frame = match pool.TryGetNextFrame() {
                    Ok(f) => f,
                    Err(e) if e.code().0 == 0 || e.code() == E_POINTER => break,
                    Err(e) => return Err(e),
                };
                let size = frame.ContentSize()?;
                if size.Width < self.region.right as i32 || size.Height < self.region.bottom as i32
                {
                    return Err(windows::core::Error::new(
                        E_FAIL,
                        "Display dimensions changed",
                    ));
                }
                let src: ID3D11Texture2D = frame
                    .Surface()?
                    .cast::<IDirect3DDxgiInterfaceAccess>()?
                    .GetInterface()?;
                self.ctx
                    .CopySubresourceRegion(&self.base, 0, 0, 0, 0, &src, 0, Some(&self.region));
                frame.Close()?;
                n += 1
            }
            Ok(n)
        }
    }
    pub fn cursor(&self) -> Option<(i32, i32, bool)> {
        unsafe {
            let mut p = POINT::default();
            if self.style != 3 && GetCursorPos(&mut p).is_ok() && self.area.has(p.x, p.y) {
                let pressed = GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0
                    || GetAsyncKeyState(VK_RBUTTON.0 as i32) < 0;
                Some((p.x - self.area.x, p.y - self.area.y, pressed))
            } else {
                None
            }
        }
    }
    pub fn convert(&self, cursor: Option<(i32, i32, bool)>) -> Result<ID3D11Texture2D> {
        unsafe {
            self.ctx.CopyResource(&self.work, &self.base);
            if let Some((px, py, pressed)) = cursor {
                self.pointer.draw(px, py, pressed)?
            }
            let out = texture(
                &self.dev,
                self.area,
                DXGI_FORMAT_NV12,
                D3D11_BIND_RENDER_TARGET.0 as _,
            )?;
            let mut view = None;
            self.video.CreateVideoProcessorOutputView(
                &out,
                &self.en,
                &D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                },
                Some(&mut view),
            )?;
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(Some(self.input.clone())),
                ..Default::default()
            };
            let r = self.vc.VideoProcessorBlt(
                &self.vp,
                view.as_ref().unwrap(),
                0,
                std::slice::from_ref(&stream),
            );
            ManuallyDrop::drop(&mut stream.pInputSurface);
            r?;
            Ok(out)
        }
    }
}
impl Drop for Gpu {
    fn drop(&mut self) {
        if let Some((pool, session)) = &self.capture {
            let _ = session.Close();
            let _ = pool.Close();
        }
    }
}
