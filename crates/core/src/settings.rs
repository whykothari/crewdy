//! Reads and writes settings.json in the data folder. The type is `crewdy_protocol::Settings`.

use crate::{Result, data_dir};
pub use crewdy_protocol::Settings;
use std::path::PathBuf;

pub const APPEARANCES: [&str; 3] = ["system", "light", "dark"];
pub const SPEEDS: std::ops::RangeInclusive<f32> = 0.5..=2.0;

fn path() -> PathBuf {
    data_dir().join("settings.json")
}

/// A missing or bad file gives the defaults.
pub fn load() -> Settings {
    std::fs::read(path())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn check(settings: &Settings) -> Result<()> {
    if !APPEARANCES.contains(&settings.appearance.as_str()) {
        return Err("Use system, light, or dark".into());
    }
    if !SPEEDS.contains(&settings.speed) {
        return Err("Use a speed from 0.5x to 2x".into());
    }
    if settings.audit_days == 0 {
        return Err("Keep the activity log for 1 day or more".into());
    }
    Ok(())
}

pub fn save(settings: &Settings) -> Result<()> {
    check(settings)?;
    std::fs::create_dir_all(data_dir())?;
    std::fs::write(path(), serde_json::to_vec_pretty(settings)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bad_appearance_or_speed_is_refused() {
        let bad = Settings {
            appearance: "blue".into(),
            ..Settings::default()
        };
        assert!(check(&bad).is_err());
        let fast = Settings {
            speed: 3.0,
            ..Settings::default()
        };
        assert!(check(&fast).is_err());
        assert!(check(&Settings::default()).is_ok());
    }
}
