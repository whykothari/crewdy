//! Reads and writes settings.json in the data folder. The type is `crewdy_protocol::Settings`.

use crate::{Result, data_dir, desk};
pub use crewdy_protocol::Settings;
use std::path::PathBuf;

pub const APPEARANCES: [&str; 3] = ["system", "light", "dark"];
pub const SPEEDS: std::ops::RangeInclusive<f32> = 0.5..=2.0;

const FOLLOW_UP_LIMIT: u32 = 60;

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

/// True for a time such as "07:30".
fn is_time(text: &str) -> bool {
    let part = |text: &str, limit: u8| text.len() == 2 && text.parse().is_ok_and(|value: u8| value < limit);
    text.split_once(':').is_some_and(|(hour, minute)| part(hour, 24) && part(minute, 60))
}

/// True when the local time `now`, such as "23:10", is in the quiet hours. They can go over midnight.
pub fn is_quiet(settings: &Settings, now: &str) -> bool {
    let (from, to) = (settings.quiet_from.as_str(), settings.quiet_to.as_str());
    if from <= to { from <= now && now < to } else { now >= from || now < to }
}

pub fn check(settings: &Settings) -> Result<()> {
    if !APPEARANCES.contains(&settings.appearance.as_str()) {
        return Err("Use system, light, or dark".into());
    }
    if !SPEEDS.contains(&settings.speed) {
        return Err("Use a speed from 0.5x to 2x".into());
    }
    if settings.follow_up_seconds > FOLLOW_UP_LIMIT {
        return Err(format!("Use {FOLLOW_UP_LIMIT} seconds or fewer for an answer").into());
    }
    if !settings.quick_keys.is_empty() && !desk::QUICK_KEYS.contains(&settings.quick_keys.as_str()) {
        return Err("Crewdy does not know these keys for the quick chat".into());
    }
    if !settings.hold_key.is_empty() && !desk::HOLD_KEYS.contains(&settings.hold_key.as_str()) {
        return Err("Crewdy does not know this key to hold".into());
    }
    if settings.audit_days == 0 {
        return Err("Keep the activity log for 1 day or more".into());
    }
    let (from, to) = (&settings.quiet_from, &settings.quiet_to);
    if from.is_empty() != to.is_empty() || [from, to].iter().any(|time| !time.is_empty() && !is_time(time)) {
        return Err("Use a start and an end such as 22:00 and 07:00 for quiet hours".into());
    }
    Ok(())
}

/// The settings that the window sends. The limits of the bots stay as they are on disk, because only `set_sandbox` checks
/// them and asks before it opens something. The window can also send older ones back with another switch.
pub fn from_window(wanted: Settings, old: &Settings) -> Settings {
    Settings { sandbox: old.sandbox.clone(), ..wanted }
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

    #[test]
    fn a_switch_in_the_window_never_changes_the_limits() {
        let limits = |preset: &str| crewdy_protocol::Sandbox { preset: preset.into(), ..crewdy_protocol::Sandbox::default() };
        let old = Settings { sandbox: limits("strict"), ..Settings::default() };
        let wanted = Settings { sandbox: limits("open"), wake_sound: false, ..Settings::default() };
        assert_eq!(from_window(wanted.clone(), &old), Settings { sandbox: limits("strict"), ..wanted });
    }

    #[test]
    fn quiet_hours_go_over_midnight() {
        let set = |from: &str, to: &str| Settings { quiet_from: from.into(), quiet_to: to.into(), ..Settings::default() };
        let night = set("22:00", "07:00");
        check(&night).unwrap();
        for (now, quiet) in [("21:59", false), ("22:00", true), ("03:00", true), ("07:00", false), ("12:00", false)] {
            assert_eq!(is_quiet(&night, now), quiet, "{now}");
        }
        assert!(is_quiet(&set("12:00", "13:00"), "12:30") && !is_quiet(&set("12:00", "13:00"), "13:00"));
        assert!(!is_quiet(&Settings::default(), "00:00") && !is_quiet(&set("08:00", "08:00"), "08:00"));
        for (from, to) in [("22:00", ""), ("25:00", "07:00"), ("7:00", "08:00"), ("22:60", "07:00")] {
            assert!(check(&set(from, to)).is_err(), "{from} {to}");
        }
    }
}
