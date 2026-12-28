//! The settings that the app keeps between runs.
//!
//! They are stored as JSON in `sync-mpv/settings.json` inside the configuration
//! folder: `$XDG_CONFIG_HOME` or `~/.config` on Linux, and
//! `~/Library/Application Support` on macOS.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The accent colors that the settings offer. The first is the default.
pub const ACCENTS: [u32; 6] = [0x6750A4, 0x006A6A, 0x3B6939, 0x8B5000, 0xB3261E, 0x415F91];

/// Everything the user can set.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The name others see.
    pub name: String,
    /// The server address as the user typed it.
    pub server: String,
    /// The server password, if the server has one.
    pub password: String,
    /// The mpv program. Empty means `mpv` from `PATH`.
    pub program: String,
    /// Folders to search for files that others add.
    pub folders: Vec<PathBuf>,
    /// Whether chat and room events appear on the video.
    pub chat_on_video: bool,
    /// An index into [`ACCENTS`].
    pub accent: usize,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            name: String::new(),
            server: String::new(),
            password: String::new(),
            program: String::new(),
            folders: Vec::new(),
            chat_on_video: true,
            accent: 0,
        }
    }
}

impl Settings {
    /// Returns the accent color as `0xRRGGBB`.
    pub fn accent_color(&self) -> u32 {
        ACCENTS.get(self.accent).copied().unwrap_or(ACCENTS[0])
    }
}

fn path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let base = if cfg!(target_os = "macos") {
        home?.join("Library").join("Application Support")
    } else {
        match std::env::var_os("XDG_CONFIG_HOME") {
            Some(folder) if !folder.is_empty() => PathBuf::from(folder),
            _ => home?.join(".config"),
        }
    };
    Some(base.join("sync-mpv").join("settings.json"))
}

/// Reads the settings, or returns the defaults if there are none yet.
///
/// A file that cannot be read is moved aside, so that saving does not destroy
/// what the user wrote.
pub fn load() -> Settings {
    let Some(path) = path() else {
        return Settings::default();
    };
    let Ok(text) = fs::read_to_string(&path) else {
        return Settings::default();
    };
    match serde_json::from_str(&text) {
        Ok(settings) => settings,
        Err(error) => {
            eprintln!(
                "The settings file {} has a mistake: {error}",
                path.display()
            );
            let _ = fs::rename(&path, path.with_extension("json.broken"));
            Settings::default()
        }
    }
}

/// Writes the settings. A failure is reported and otherwise ignored, because the
/// app works without saved settings.
pub fn save(settings: &Settings) {
    let Some(path) = path() else {
        return;
    };
    let result = (|| -> std::io::Result<()> {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let text = serde_json::to_string_pretty(settings).map_err(std::io::Error::other)?;
        let temporary = path.with_extension("json.new");
        fs::write(&temporary, text)?;
        fs::rename(&temporary, &path)
    })();
    if let Err(error) = result {
        eprintln!("Could not save the settings to {}: {error}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_take_their_defaults() -> Result<(), serde_json::Error> {
        let settings: Settings = serde_json::from_str(r#"{"name":"Ada"}"#)?;

        assert_eq!(settings.name, "Ada");
        assert!(settings.chat_on_video);
        Ok(())
    }

    #[test]
    fn an_accent_out_of_range_falls_back_to_the_first() {
        let settings = Settings {
            accent: 99,
            ..Settings::default()
        };

        assert_eq!(settings.accent_color(), ACCENTS[0]);
    }
}
