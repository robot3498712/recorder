#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
mod draw;
#[cfg(windows)]
mod engine;
#[cfg(any(windows, test))]
mod model;
#[cfg(windows)]
mod platform;
#[cfg(windows)]
mod shapes;
fn main() {
    #[cfg(windows)]
    if let Err(e) = platform::run() {
        eprintln!("{e}");
        std::process::exit(1)
    }
    #[cfg(not(windows))]
    {
        eprintln!("not supported yet");
        std::process::exit(1)
    }
}
