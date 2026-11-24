//! Crewdy without a window. The desktop app in crates/app is one host for this crate. It does not depend on Tauri,
//! so `cargo test -p crewdy-core` tests it alone, and a server can use it later.

pub mod api;
pub mod bpe;
pub mod harness;
pub mod history;
pub mod platform;
pub mod settings;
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

/// Tests and `crewdy serve --test` set this to a temp folder, so they never touch real bots or chats.
pub const DATA_DIR_VAR: &str = "CREWDY_DATA_DIR";

pub fn data_dir() -> PathBuf {
    std::env::var_os(DATA_DIR_VAR).map_or_else(|| data_dir_named("Crewdy", "crewdy"), PathBuf::from)
}

pub fn state_path() -> PathBuf {
    data_dir().join("state.json")
}

pub fn models_dir() -> PathBuf {
    data_dir().join("models")
}

/// The app was named Crew, and Intercom before that. The old folder holds the models and the voice print, so it
/// moves once.
pub fn move_old_data() -> std::io::Result<()> {
    if std::env::var_os(DATA_DIR_VAR).is_some() {
        return Ok(());
    }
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
    }?;
    // Avatars were alias icons when Crewdy imported other products' bots.
    let (old, new) = (data_dir().join("alias-icons"), avatars_dir());
    if old.exists() && !new.exists() {
        std::fs::rename(old, new)?;
    }
    Ok(())
}

pub fn avatars_dir() -> PathBuf {
    data_dir().join("avatars")
}
