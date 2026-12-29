use crate::model::Area;
use crate::{engine::Res, model::Settings};
use std::{
    fs,
    path::{Path, PathBuf},
};
pub fn run(
    ui: impl FnOnce() -> Res<()>,
    primary: impl FnOnce() -> Res<Option<Area>>,
    record: impl FnOnce(&Path, &Settings, Option<Area>, u32) -> Res<String>,
) -> Res<()> {
    let mut args = std::env::args().skip(1);
    let Some(first) = args.next() else {
        return ui();
    };
    if first != "--record" {
        return Err("Expected --record out.mp4 --seconds N".into());
    }
    let path = std::path::absolute(args.next().ok_or("Missing output filename")?)?;
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
    {
        return Err("The output filename must end with .mp4".into());
    }
    let mut s = Settings::new(PathBuf::new());
    let mut seconds = None;
    while let Some(k) = args.next() {
        let v = args.next().ok_or("Missing option value")?;
        if k == "--seconds" {
            seconds = Some(v.parse::<u32>()?)
        } else if !matches!(
            k.as_str(),
            "--area" | "--fps" | "--quality" | "--audio" | "--cursor"
        ) || s.set(&k[2..], &v).is_none()
        {
            return Err(format!("Invalid option {k} {v}").into());
        }
    }
    let seconds = seconds
        .filter(|n| *n > 0)
        .ok_or("Expected --seconds N greater than zero")?;
    let a = match s.area {
        Some(a) => Some(a),
        None => primary()?,
    };
    let stats = path.with_extension("stats.txt");
    fs::File::create_new(&path)?;
    let mut report_file = fs::File::create_new(&stats).inspect_err(|_| {
        let _ = fs::remove_file(&path);
    })?;
    use std::io::Write;
    match record(&path, &s, a, seconds) {
        Ok(report) => {
            report_file.write_all(report.as_bytes())?;
            Ok(())
        }
        Err(e) => {
            let _ = fs::remove_file(&path);
            let _ = writeln!(report_file, "error={e}");
            Err(e)
        }
    }
}
