//! Interface de personnalisation de Hyprsimple (Slint). Ne tourne que lorsqu'elle est ouverte.
mod boot;
mod client;
mod cursor;
mod initramfs;
mod labels;
mod login;
mod model;
mod modes;
mod picker;
mod service;
mod store;
mod sysconf;
mod ui;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("usage: hyprset [--page 0-13] [--scheme dark|light]");
        return;
    }
    if let Err(e) = ui::run(ui::parse_args(&args), service::Env::from_system()) {
        eprintln!("hyprset: {e}");
        std::process::exit(1);
    }
}
