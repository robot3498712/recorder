use super::shapes;

/// winit and the bundle's PNG encoder both expect straight RGBA.
pub fn rgba(n: u32) -> Vec<u8> {
    let mut image = shapes::raster(n, n, n as f32 / 26., (13., 13.), &|x, y| {
        shapes::button(x, y, false)
    });
    for pixel in image.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        let alpha = pixel[3].max(1) as u32;
        for c in &mut pixel[..3] {
            *c = (*c as u32 * 255 / alpha).min(255) as u8;
        }
    }
    image
}
