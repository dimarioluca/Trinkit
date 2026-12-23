use directories::BaseDirs;
use std::fs;
use std::path::Path;

const LOGO: &[u8] = include_bytes!("../ui/elements/Logo.png");

/// writes `content` to `path` only if the file is missing or different.
fn write_if_changed(path: &Path, content: &[u8]) -> std::io::Result<()> {
    if fs::read(path).ok().as_deref() == Some(content) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content)
}

/// installs trinkit.desktop and the icon in ~/.local/share
pub fn install() -> std::io::Result<()> {
    let Some(dirs) = BaseDirs::new() else { return Ok(()) };
    let data = dirs.data_dir(); // ~/.local/share
    let exe = std::env::current_exe()?;

    let desktop = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Trinkit\n\
         Exec=\"{}\"\n\
         Icon=trinkit\n\
         Categories=Game;Emulator;\n\
         StartupWMClass=trinkit\n",
        exe.display()
    );

    write_if_changed(&data.join("icons/hicolor/48x48/apps/trinkit.png"), LOGO)?;
    write_if_changed(&data.join("applications/trinkit.desktop"), desktop.as_bytes())?;
    Ok(())
}