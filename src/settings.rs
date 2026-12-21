use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub last_folder: Option<PathBuf>,
    pub last_rom: Option<PathBuf>,
    pub covers_enabled: Option<bool>,
    pub muted: bool,
    pub fullscreen: bool,
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        let content = match fs::read(path) {
            Ok(content) => content,
            Err(e) => {
                if e.kind() != io::ErrorKind::NotFound {
                    eprintln!("Warning: could not read {}: {e}", path.display());
                }
                return Self::default();
            }
        };

        serde_json::from_slice(&content).unwrap_or_else(|e| {
            eprintln!("Warning: ignoring invalid settings in {}: {e}", path.display());
            Self::default()
        })
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let partial_path = path.with_extension("partial");
        fs::write(&partial_path, serde_json::to_vec_pretty(self)?)?;
        fs::rename(&partial_path, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary_path(name: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("gb_emulator_{name}_{}", std::process::id()))
            .join("settings.json")
    }

    #[test]
    fn missing_file_gives_defaults() {
        assert_eq!(
            Settings::load(&temporary_path("missing")),
            Settings::default()
        );
    }

    #[test]
    fn settings_survive_a_round_trip() {
        let path = temporary_path("round_trip");
        let settings = Settings {
            last_folder: Some(PathBuf::from("C:/giochi/città")),
            last_rom: Some(PathBuf::from("sample.gb")),
            covers_enabled: Some(false),
            muted: true,
            fullscreen: true,
        };

        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn broken_or_partial_files_do_not_fail() {
        let path = temporary_path("broken");
        fs::create_dir_all(path.parent().unwrap()).unwrap();

        fs::write(&path, b"{ not json").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());

        fs::write(&path, br#"{ "covers_enabled": true, "unknown": 1 }"#).unwrap();
        assert_eq!(
            Settings::load(&path),
            Settings {
                covers_enabled: Some(true),
                ..Settings::default()
            }
        );
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
