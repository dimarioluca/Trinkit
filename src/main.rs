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

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.len() >= 3 && args[1] == "--emulator" {
        let fullscreen = args[3..].iter().any(|arg| arg == "--fullscreen");
        if let Err(e) = emulator::run(&args[2], fullscreen) {
            eprintln!("Emulator error: {e}");
            std::process::exit(1);
        }
        return;
    }

    if let Err(e) = launcher::run() {
        eprintln!("Launcher error: {e}");
        std::process::exit(1);
    }
}