//! Crewdy without a window. The desktop app in crates/app is one host for this crate. It does not depend on Tauri,
//! so `cargo test -p crewdy-core` tests it alone, and a server can use it later.

pub mod api;
mod apps;
mod approvals;
mod attached;
mod audit;
mod away;
pub mod bpe;
mod browser;
mod bugs;
mod calls;
mod catalog;
mod chats;
mod checks;
mod comments;
mod connect;
mod db;
mod delegate;
pub mod desk;
mod drafts;
mod fetch;
mod files;
mod forms;
pub mod gateway;
mod harness;
mod hash;
mod history;
mod ideas;
mod import;
mod learn;
mod made;
mod makes;
mod mascot;
mod mcp;
mod memory;
pub mod models;
mod outgoing;
pub mod outside;
pub mod phone;
mod pages;
mod pdf;
mod personal;
pub mod platform;
mod profile;
mod redact;
mod routines;
mod sandbox;
mod schedule;
mod secrets;
pub mod settings;
mod setup;
mod share;
mod shell;
mod side;
mod signin;
mod skills;
pub mod speech;
pub mod state;
mod talk;
mod tasks;
mod turns;
mod web;

pub use bugs::watch_crashes;

use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// A new secret for a client or an agent, with 256 random bits.
pub fn new_token() -> Result<String> {
    use base64::Engine as _;
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(base64::prelude::BASE64_URL_SAFE_NO_PAD.encode(bytes))
}

/// Makes a folder with a name that nothing else has, and returns its real path.
fn new_folder(above: &std::path::Path, name: &str) -> Result<std::path::PathBuf> {
    let folder = above.join(format!("{name}-{}", new_token()?));
    std::fs::create_dir_all(&folder)?;
    Ok(folder.canonicalize()?)
}

/// Makes a file or folder that only this user can open, because chats and instructions are private.
fn only_mine(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if path.is_dir() { 0o700 } else { 0o600 };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    }
    Ok(())
}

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
    if !new.exists() {
        let old = [("Crew", "crew"), ("Intercom", "intercom")]
            .into_iter()
            .map(|(mac, linux)| data_dir_named(mac, linux))
            .find(|old| old.exists());
        if let Some(old) = old {
            std::fs::rename(old, &new)?;
        }
    }
    // Avatars were alias icons when Crewdy imported other products' bots.
    let (old, avatars) = (new.join("alias-icons"), avatars_dir());
    if old.exists() && !avatars.exists() {
        std::fs::rename(old, avatars)?;
    }
    // A file that stays does no harm, so Crewdy still starts.
    if let Err(error) = remove_bridge_files(&new) {
        eprintln!("Crewdy could not delete the old bridge files in {}: {error}", new.display());
    }
    Ok(())
}

/// The files of the removed bridge. `bridge.json` can hold a bridge token, so Crewdy deletes them and does not move them.
const BRIDGE_FILES: [&str; 3] = ["bridge.json", "requests.log", "host-icons"];

fn remove_bridge_files(dir: &std::path::Path) -> std::io::Result<()> {
    for name in BRIDGE_FILES {
        let path = dir.join(name);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&path)?,
            Ok(_) => std::fs::remove_file(&path)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

pub fn avatars_dir() -> PathBuf {
    data_dir().join("avatars")
}

/// The folder of one bot: its instructions, and `files`, where its agent works.
pub fn bot_dir(id: &str) -> PathBuf {
    data_dir().join("bots").join(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_bridge_files_are_deleted_and_the_rest_stays() {
        let dir = std::env::temp_dir().join(format!("crewdy-bridge-files-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("host-icons")).unwrap();
        std::fs::write(dir.join("host-icons/dot.png"), b"png").unwrap();
        std::fs::write(dir.join("bridge.json"), b"{\"token\":\"old\"}").unwrap();
        std::fs::write(dir.join("requests.log"), b"log").unwrap();
        std::fs::write(dir.join("state.json"), b"{}").unwrap();
        remove_bridge_files(&dir).unwrap();
        remove_bridge_files(&dir).unwrap();
        for name in BRIDGE_FILES {
            assert!(!dir.join(name).exists(), "{name} is still there");
        }
        assert!(dir.join("state.json").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
