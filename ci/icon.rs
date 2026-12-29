#[path = "../src/desktop/icon.rs"]
mod icon;
#[path = "../src/shapes.rs"]
pub mod shapes;

fn main() {
    let n: u32 = std::env::args().nth(1).unwrap().parse().unwrap();
    use std::io::Write;
    std::io::stdout().write_all(&icon::rgba(n)).unwrap();
}
