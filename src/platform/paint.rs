use super::*;
use crate::draw::Canvas;
use windows::core::w;
pub struct Surface {
    pub dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    font: HFONT,
    old_font: HGDIOBJ,
    bounds: Area,
    scale: f32,
}
fn color(rgb: u32) -> COLORREF {
    COLORREF(rgb.swap_bytes() >> 8)
}
impl Surface {
    pub fn new(dc: HDC, bounds: Area, scale: f32) -> Self {
        unsafe {
            let mem = CreateCompatibleDC(Some(dc));
            let bmp = CreateCompatibleBitmap(dc, bounds.w, bounds.h);
            let old = SelectObject(mem, bmp.into());
            let font = CreateFontW(
                -(11. * scale).round() as i32,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI"),
            );
            let old_font = SelectObject(mem, font.into());
            SetBkMode(mem, TRANSPARENT);
            Self {
                dc: mem,
                bmp,
                old,
                font,
                old_font,
                bounds,
                scale,
            }
        }
    }
    fn coords(&self, a: Area) -> RECT {
        let f = |v: i32| (v as f32 * self.scale).round() as i32;
        RECT {
            left: f(a.x) - self.bounds.x,
            top: f(a.y) - self.bounds.y,
            right: f(a.right()) - self.bounds.x,
            bottom: f(a.bottom()) - self.bounds.y,
        }
    }
    pub fn show(&self, target: HDC) {
        unsafe {
            let _ = BitBlt(
                target,
                0,
                0,
                self.bounds.w,
                self.bounds.h,
                Some(self.dc),
                0,
                0,
                SRCCOPY,
            );
        }
    }
    pub fn snapshot(b: Area) -> Res<Self> {
        unsafe {
            let dc = GetDC(None);
            let s = Self::new(dc, b, 1.);
            let result = BitBlt(s.dc, 0, 0, b.w, b.h, Some(dc), b.x, b.y, SRCCOPY);
            ReleaseDC(None, dc);
            result?;
            let white = Self::new(s.dc, Area::new(0, 0, 1, 1), 1.);
            white.rect(Area::new(0, 0, 1, 1), 0xffffff);
            let _ = AlphaBlend(
                s.dc,
                0,
                0,
                b.w,
                b.h,
                white.dc,
                0,
                0,
                1,
                1,
                BLENDFUNCTION {
                    SourceConstantAlpha: 74,
                    ..Default::default()
                },
            );
            Ok(s)
        }
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            SelectObject(self.dc, self.old_font);
            let _ = DeleteObject(self.font.into());
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}
impl Canvas for Surface {
    fn rect(&self, a: Area, rgb: u32) {
        unsafe {
            let brush = CreateSolidBrush(color(rgb));
            FillRect(self.dc, &self.coords(a), brush);
            let _ = DeleteObject(brush.into());
        }
    }
    fn text(&self, a: Area, label: &str, rgb: u32, underline: bool) {
        unsafe {
            SetTextColor(self.dc, color(rgb));
            let mut buf: Vec<_> = label.encode_utf16().collect();
            DrawTextW(
                self.dc,
                &mut buf,
                &mut self.coords(a),
                DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            if underline {
                self.rect(Area::new(a.x, a.y + a.h / 2 + 5, a.w, 1), rgb)
            }
        }
    }
    fn image(&self, a: Area, shape: &dyn Fn(f32, f32) -> crate::shapes::Rgba) {
        unsafe {
            let r = self.coords(a);
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let origin = (a.w as f32 / 2., a.h as f32 / 2.);
            let pixels = crate::shapes::raster(w as _, h as _, self.scale, origin, shape);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as _,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
                return;
            };
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast(), pixels.len());
            let mem = CreateCompatibleDC(Some(self.dc));
            let old = SelectObject(mem, bmp.into());
            let blend = BLENDFUNCTION {
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as _,
                ..Default::default()
            };
            let _ = AlphaBlend(self.dc, r.left, r.top, w, h, mem, 0, 0, w, h, blend);
            SelectObject(mem, old);
            let _ = DeleteDC(mem);
            let _ = DeleteObject(bmp.into());
        }
    }
    fn width(&self, label: &str) -> i32 {
        unsafe {
            let mut size = SIZE::default();
            let _ = GetTextExtentPoint32W(
                self.dc,
                &label.encode_utf16().collect::<Vec<_>>(),
                &mut size,
            );
            (size.cx as f32 / self.scale).ceil() as i32
        }
    }
}
