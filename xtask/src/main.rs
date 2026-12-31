//! `cargo xtask <task>`. `contract` checks our types against Silo's specification. `shot`: run a program in a headless Wayland session on the real GPU, drive it
//! with a keyboard and a pointer, and capture what it shows.

mod contract;
mod pointer;
mod shot;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("contract") => contract::run(&args[1..]),
        Some("shot") => shot::run(&args[1..]),
        _ => {
            eprintln!(
                "usage: cargo xtask contract <openapi.json>\n       cargo xtask shot [options] <script> [-- program arguments]\n\n{}",
                shot::HELP
            );
            std::process::exit(2);
        }
    }
}
