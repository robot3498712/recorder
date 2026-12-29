//! Smooth, resolution-independent artwork. Portable: also compiled into build.rs for the app icon.
//! Shapes are signed distances (negative inside), colours are straight RGBA from 0 to 1.
pub type Rgba = [f32; 4];
const GRID: u32 = 8;

/// Paints `f` on w x h pixels as premultiplied BGRA, averaging a grid of samples per pixel.
pub fn raster(
    w: u32,
    h: u32,
    scale: f32,
    origin: (f32, f32),
    f: &dyn Fn(f32, f32) -> Rgba,
) -> Vec<u8> {
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    let n = (GRID * GRID) as f32;
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0f32; 4];
            for i in 0..GRID * GRID {
                let u = x as f32 + ((i % GRID) as f32 + 0.5) / GRID as f32;
                let v = y as f32 + ((i / GRID) as f32 + 0.5) / GRID as f32;
                let c = f(u / scale - origin.0, v / scale - origin.1);
                for (s, p) in sum
                    .iter_mut()
                    .zip([c[2] * c[3], c[1] * c[3], c[0] * c[3], c[3]])
                {
                    *s += p
                }
            }
            out.extend(sum.map(|s| (s / n * 255. + 0.5) as u8))
        }
    }
    out
}
fn over(top: Rgba, base: Rgba) -> Rgba {
    let a = top[3] + base[3] * (1. - top[3]);
    if a <= 0. {
        return [0.; 4];
    }
    let mix = |i: usize| (top[i] * top[3] + base[i] * base[3] * (1. - top[3])) / a;
    [mix(0), mix(1), mix(2), a]
}
fn gray(v: f32, a: f32) -> Rgba {
    [v, v, v, a]
}
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0., 1.)
}
fn round_box(x: f32, y: f32, half: f32, radius: f32) -> f32 {
    let (dx, dy) = (x.abs() - half + radius, y.abs() - half + radius);
    dx.max(0.).hypot(dy.max(0.)) + dx.max(dy).min(0.) - radius
}
fn polygon(points: &[(f32, f32)], x: f32, y: f32) -> f32 {
    let mut best = f32::MAX;
    let mut inside = false;
    let mut b = points[points.len() - 1];
    for &a in points {
        let (ex, ey) = (b.0 - a.0, b.1 - a.1);
        let (px, py) = (x - a.0, y - a.1);
        let t = ((px * ex + py * ey) / (ex * ex + ey * ey)).clamp(0., 1.);
        best = best.min((px - ex * t).hypot(py - ey * t));
        if (a.1 > y) != (b.1 > y) && x < ex * (y - a.1) / ey + a.0 {
            inside = !inside
        }
        b = a
    }
    if inside { -best } else { best }
}

/// Record or stop button around (0, 0), radius 12.
pub fn button(x: f32, y: f32, stop: bool) -> Rgba {
    let r = x.hypot(y);
    if r > 12. {
        return [0.; 4];
    }
    let mut c = gray(lerp(0.99, 0.70, (y + 12.) / 24.), 1.);
    if r > 11. {
        c = gray(lerp(0.80, 0.42, (y + 12.) / 24.), 1.)
    }
    let (d, t) = if stop {
        (round_box(x, y, 5., 1.2), (y + 5.) / 10.)
    } else {
        (r - 5.5, (y + 5.5) / 11.)
    };
    if d < 0. {
        c = [
            lerp(1., 0.83, t),
            lerp(0.16, 0., t),
            lerp(0.18, 0.06, t),
            1.,
        ]
    }
    c
}
/// Options arrow around (0, 0), 12 wide and 6 high.
pub fn chevron(x: f32, y: f32, enabled: bool) -> Rgba {
    let inside = polygon(&[(-6., -3.), (6., -3.), (0., 3.)], x, y) < 0.;
    gray(
        if enabled { 1. } else { 0.53 },
        if inside { 1. } else { 0. },
    )
}

/// Half the size of the square cursor image, with the hotspot in its centre.
pub const CURSOR_HALF: f32 = 26.;
const ARROW: [(f32, f32); 7] = [
    (0., 0.),
    (0., 16.4),
    (3.8, 12.9),
    (6.5, 19.1),
    (9.3, 17.9),
    (6.7, 11.8),
    (11.9, 11.8),
];
/// Mouse cursor with the hotspot at (0, 0). Styles: 0 black, 1 white, 2 white with yellow glow.
pub fn cursor(x: f32, y: f32, style: usize, pressed: bool) -> Rgba {
    let dark = style == 0;
    let mut c = [0.; 4];
    if style == 2 {
        let t = 1. - (x - 4.).hypot(y - 8.) / 18.;
        let t = t.clamp(0., 1.);
        c = [1., 0.9, 0., 0.75 * t * t * (3. - 2. * t)]
    }
    if pressed {
        let d = (x.hypot(y) - 21.).abs();
        if d < 2.6 {
            c = over(gray(if dark { 1. } else { 0.08 }, 0.8), c)
        }
        if d < 1.5 {
            c = gray(if dark { 0.12 } else { 1. }, 1.)
        }
    }
    // Centre the outline on a pixel column, so the straight left edge stays crisp.
    let (x, y) = (x - 0.5, y - 0.5);
    let shade = (1. - polygon(&ARROW, x - 1., y - 1.8).max(0.) / 3.2).clamp(0., 1.);
    c = over(gray(0., 0.35 * shade * shade), c);
    let d = polygon(&ARROW, x, y);
    if d < 0.55 {
        c = gray(if dark { 1. } else { 0.04 }, 1.)
    }
    if d < -0.6 {
        c = gray(if dark { 0.04 } else { 1. }, 1.)
    }
    c
}
