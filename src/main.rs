#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod bus;
mod cartridge;
mod cpu;
mod joypad;
mod ppu;
mod timer;

mod covers;
mod emulator;
mod icons;
mod launch_timeline;
mod launcher;
mod settings;
mod sounds;

#[cfg(target_os = "linux")]
mod linux_icon;

fn main() {
    let args: Vec<String> = std::env::args().collect();

    #[cfg(target_os = "linux")]
    let _ = linux_icon::install();

    if args.len() >= 3 && args[1] == "--emulator" {
        let fullscreen = args[3..].iter().any(|arg| arg == "--fullscreen");
        if let Err(e) = emulator::run(&args[2], fullscreen) {
            eprintln!("Emulator error: {e}");
            std::process::exit(1);
        }
        return;
    }

    let _ = slint::BackendSelector::new().select(); // initializes slint, neaded for the logo
    let _ = slint::set_xdg_app_id("trinkit");
    if let Err(e) = launcher::run() {
        eprintln!("Launcher error: {e}");
        std::process::exit(1);
    }
}