pub mod account;
pub mod bpe;
pub mod bridge;
pub mod platform;
pub mod settings;
pub mod setup;
pub mod speech;
pub mod state;

use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn data_dir_named(mac: &str, linux: &str) -> PathBuf {
    let home = std::env::home_dir().expect("home directory");
    if cfg!(target_os = "macos") {
        return home.join("Library/Application Support").join(mac);
    }
    std::env::var_os("XDG_DATA_HOME")
        .map_or_else(|| home.join(".local/share"), PathBuf::from)
        .join(linux)
}

pub fn data_dir() -> PathBuf {
    data_dir_named("Crewdy", "crewdy")
}

/// The app was named Crew, and Intercom before that. The old folder holds the models and the voice print, so it
/// moves once.
pub fn move_old_data() -> std::io::Result<()> {
    let new = data_dir();
    if new.exists() {
        return Ok(());
    }
    let old = [("Crew", "crew"), ("Intercom", "intercom")]
        .into_iter()
        .map(|(mac, linux)| data_dir_named(mac, linux))
        .find(|old| old.exists());
    match old {
        Some(old) => std::fs::rename(old, new),
        None => Ok(()),
    }
}
