#![cfg_attr(windows, windows_subsystem = "windows")]
mod cli;
mod draw;
mod engine;
mod model;
#[cfg(windows)]
mod platform;
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[path = "desktop/mod.rs"]
mod platform;
mod shapes;
fn main() {
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    if let Err(e) = platform::run() {
        eprintln!("{e}");
        std::process::exit(1)
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        eprintln!("not supported yet");
        std::process::exit(1)
    }
}
