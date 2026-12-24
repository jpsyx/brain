#[path = "../tests/fixtures/m1/screen.rs"]
mod screen;

fn main() {
    if let Err(error) = screen::run_stdio() {
        eprintln!("m2_screen error: {error}");
        std::process::exit(1);
    }
}
