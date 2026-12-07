//! Interface de personnalisation de Hyprsimple (Slint). Ne tourne que lorsqu'elle est ouverte.
mod boot;
mod client;
mod cursor;
mod model;
mod picker;
mod service;
mod store;
mod ui;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("usage: hyprsimple-settings [--page 0-10] [--scheme dark|light]");
        return;
    }
    if let Err(e) = ui::run(ui::parse_args(&args), service::Env::from_system()) {
        eprintln!("hyprsimple-settings: {e}");
        std::process::exit(1);
    }
}
