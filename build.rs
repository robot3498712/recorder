use std::{env, fs, path::PathBuf, process::Command};
#[allow(dead_code)]
#[path = "src/shapes.rs"]
mod shapes;
fn main() {
    println!("cargo:rerun-if-changed=src/shapes.rs");
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    // One hand-rendered image per size, so Windows never has to scale the icon badly.
    const SIZES: [u32; 7] = [16, 20, 24, 32, 48, 64, 128];
    let mut ico = vec![0, 0, 1, 0, SIZES.len() as u8, 0];
    let mut images = vec![];
    for n in SIZES {
        let mask = n.div_ceil(32) * 4 * n;
        let offset = 6 + 16 * SIZES.len() + images.len();
        ico.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        ico.extend((40 + n * n * 4 + mask).to_le_bytes());
        ico.extend((offset as u32).to_le_bytes());
        for v in [40, n, n * 2, 0x200001, 0, n * n * 4, 0, 0, 0, 0] {
            images.extend(v.to_le_bytes())
        }
        let shape = |x: f32, y: f32| shapes::button(x, y, false);
        let mut pixels = shapes::raster(n, n, n as f32 / 24.5, (12.25, 12.25), &shape);
        for p in pixels.as_chunks_mut::<4>().0 {
            let a = p[3].max(1) as u32;
            for c in &mut p[..3] {
                *c = (*c as u32 * 255 / a).min(255) as u8
            }
        }
        for row in pixels.chunks_exact(n as usize * 4).rev() {
            images.extend(row)
        }
        images.extend(vec![0; mask as usize]);
    }
    ico.extend(images);
    fs::write(dir.join("app.ico"), ico).unwrap();
    fs::write(dir.join("app.rc"), "1 ICON \"app.ico\"\n").unwrap();
    let kits = PathBuf::from(env::var_os("ProgramFiles(x86)").unwrap_or_default())
        .join("Windows Kits/10/bin");
    let rc = fs::read_dir(kits)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join("x64/rc.exe"))
        .filter(|p| p.is_file())
        .max()
        .unwrap_or_else(|| "rc.exe".into());
    assert!(
        Command::new(rc)
            .current_dir(&dir)
            .args(["/nologo", "app.rc"])
            .status()
            .unwrap()
            .success()
    );
    println!("cargo:rustc-link-arg={}", dir.join("app.res").display());
}
