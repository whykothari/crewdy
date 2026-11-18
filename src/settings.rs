//! App settings that are not about one bot. They live in settings.json in the data folder.

use crate::{Result, data_dir};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const APPEARANCES: [&str; 3] = ["system", "light", "dark"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub launch_at_login: bool,
    pub menu_bar: bool,
    pub appearance: String,
    /// The voice for a bot that has none of its own. None is the system voice.
    pub voice: Option<String>,
    pub speed: f32,
    pub speak_replies: bool,
    pub listening: bool,
    pub wake_sound: bool,
    /// A fixed public address for the bridge on port 47830. None gives a temporary tunnel on each start.
    pub tunnel_url: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            launch_at_login: false,
            menu_bar: true,
            appearance: "system".into(),
            voice: None,
            speed: 1.0,
            speak_replies: true,
            listening: true,
            wake_sound: true,
            tunnel_url: None,
        }
    }
}

fn path() -> PathBuf {
    data_dir().join("settings.json")
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read(path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn check(&self) -> Result<()> {
        if !APPEARANCES.contains(&self.appearance.as_str()) {
            return Err("Use system, light, or dark".into());
        }
        if !(0.5..=2.0).contains(&self.speed) {
            return Err("Use a speed from 0.5x to 2x".into());
        }
        Ok(())
    }

    pub fn save(&self) -> Result<()> {
        self.check()?;
        std::fs::create_dir_all(data_dir())?;
        std::fs::write(path(), serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_file_gets_the_new_defaults() {
        let settings: Settings = serde_json::from_str(r#"{"appearance":"dark"}"#).unwrap();
        assert_eq!(settings.appearance, "dark");
        assert!(settings.listening && settings.speak_replies && settings.menu_bar);
    }

    #[test]
    fn a_bad_appearance_or_speed_is_refused() {
        let bad = Settings {
            appearance: "blue".into(),
            ..Settings::default()
        };
        assert!(bad.check().is_err());
        let fast = Settings {
            speed: 3.0,
            ..Settings::default()
        };
        assert!(fast.check().is_err());
    }
}
