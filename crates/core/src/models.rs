//! Gets the speech models that wake names need. `scripts/fetch-models.sh` does the work and is a part of the program, so
//! a person who installed a package can get them too.

use crate::api::Crewdy;
use crate::harness::{self, find_program, signal};
use crate::speech::{Engine, SPEECH_MODEL, VOICE_MODEL, VOICE_MODEL_SIZE, voice_model};
use crate::{Result, models_dir, platform};
use crewdy_protocol::ModelsFetch;
use std::fs::DirEntry;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

const SCRIPT: &str = include_str!("../../../scripts/fetch-models.sh");
/// The download sizes at the addresses in the script: the archive of the speech model, and all three files.
const ARCHIVE: u64 = 310_414_022;
const TOTAL: u64 = ARCHIVE + 643_854 + VOICE_MODEL_SIZE;
const LOOK: Duration = Duration::from_millis(250);

/// The download to `folder`. A file `again` comes also when one with this name is there, and replaces it only when it is right.
fn command(folder: &Path, again: &str) -> Result<Command> {
    let mut command = platform::command(find_program("bash").ok_or("Crewdy needs bash to get the speech models")?);
    command.args(["-c", SCRIPT, "crewdy"]).arg(folder).arg(again);
    Ok(command)
}

fn files(folder: &Path) -> Vec<DirEntry> {
    std::fs::read_dir(folder).into_iter().flatten().flatten().collect()
}

fn size(folder: &Path) -> u64 {
    files(folder).iter().filter_map(|file| file.metadata().ok()).filter(|file| file.is_file()).map(|file| file.len()).sum()
}

/// The bytes on their way. The script downloads to a folder `.new.…` and moves each part out of it at its end.
fn coming(models: &Path) -> u64 {
    let new = files(models).into_iter().filter(|file| file.file_name().to_string_lossy().starts_with(".new."));
    new.map(|folder| size(&folder.path())).sum()
}

/// The bytes that are here so far.
fn done(models: &Path) -> u64 {
    size(models) + coming(models) + if models.join(SPEECH_MODEL).exists() { ARCHIVE } else { 0 }
}

/// Runs the download to its end. It ends early when `stopped` says so.
fn fetch(mut command: Command, stopped: impl Fn() -> bool, look: impl Fn()) -> Result<()> {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn()?;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if stopped() {
            signal(child.id(), "-TERM");
            child.wait()?;
            return Err("The download stopped".into());
        }
        look();
        thread::sleep(LOOK);
    };
    if status.success() {
        return Ok(());
    }
    let mut text = String::new();
    child.stderr.take().ok_or("no error output")?.read_to_string(&mut text)?;
    let last = text.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("Try again.");
    Err(format!("The download stopped. {last}").into())
}

/// `crewdy fetch-models`: the same download in a terminal.
pub fn fetch_in_terminal() -> Result<()> {
    println!("Getting the speech models, about {} MB…", TOTAL / 1_000_000);
    if command(&models_dir(), "")?.status()?.success() { Ok(()) } else { Err("The download stopped. Try again.".into()) }
}

impl Crewdy {
    /// Starts the download in the background. `View::models_fetch` shows how far it is, and `listen` waits for its end.
    pub(crate) fn fetch_models(&'static self) -> Result<()> {
        if harness::testing() {
            return Err("Test mode gets no speech models".into());
        }
        let folder = models_dir();
        if Engine::models_installed(&folder) || self.fetches_models() {
            return Ok(());
        }
        self.download(command(&folder, "")?, TOTAL, move || done(&folder), || Ok(()));
        Ok(())
    }

    /// Gets the published voice model in place of an old one, then forgets the recordings that the old one made. The window
    /// asks the person first.
    pub(crate) fn replace_voice_model(&'static self) -> Result<()> {
        if harness::testing() {
            return Err("Test mode gets no speech models".into());
        }
        let folder = models_dir();
        if voice_model(&folder) == VOICE_MODEL_SIZE || self.fetches_models() {
            return Ok(());
        }
        let command = command(&folder, VOICE_MODEL)?;
        self.download(command, VOICE_MODEL_SIZE, move || coming(&folder), || {
            self.change_state(|state| {
                state.forget_voice();
                Ok(())
            })
        });
        Ok(())
    }

    /// Runs a download in the background. `after` runs only when all of it came.
    fn download(&'static self, command: Command, total: u64, done: impl Fn() -> u64 + Send + 'static, after: impl FnOnce() -> Result<()> + Send + 'static) {
        self.set_models_fetch(Some(ModelsFetch { total, ..ModelsFetch::default() }));
        thread::spawn(move || {
            let look = || {
                // The archive goes before the model is in its place, so the bar must not go back.
                let before = self.models_fetch.lock().unwrap().as_ref().map_or(0, |fetch| fetch.done);
                self.set_models_fetch(Some(ModelsFetch { done: done().clamp(before, total), total, ..ModelsFetch::default() }));
            };
            let result = fetch(command, || self.quiet.is_stopped(), look).and_then(|()| after());
            self.set_models_fetch(result.err().map(|error| ModelsFetch { problem: error.to_string(), ..ModelsFetch::default() }));
        });
    }

    pub(crate) fn fetches_models(&self) -> bool {
        self.models_fetch.lock().unwrap().as_ref().is_some_and(|fetch| fetch.problem.is_empty())
    }

    fn set_models_fetch(&self, fetch: Option<ModelsFetch>) {
        let mut now = self.models_fetch.lock().unwrap();
        if *now != fetch {
            *now = fetch;
            drop(now);
            self.changed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::time::Instant;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn a_download_gives_its_last_error_or_stops_at_once() {
        fetch(shell("exit 0"), || false, || ()).unwrap();
        let error = fetch(shell("echo first >&2; echo 'curl: (6) no host' >&2; exit 6"), || false, || ()).unwrap_err();
        assert_eq!(error.to_string(), "The download stopped. curl: (6) no host");
        let (start, looks) = (Instant::now(), Cell::new(0));
        assert!(fetch(shell("sleep 30 & wait"), || looks.get() > 1, || looks.set(looks.get() + 1)).is_err());
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_wrong_file_does_not_replace_the_old_voice_model() {
        use std::os::unix::fs::PermissionsExt;
        let top = std::env::temp_dir().join(format!("crewdy-replace-{}", std::process::id()));
        let (models, bin) = (top.join("models"), top.join("bin"));
        std::fs::create_dir_all(models.join(SPEECH_MODEL)).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        for file in ["silero_vad.onnx", VOICE_MODEL] {
            std::fs::write(models.join(file), "old").unwrap();
        }
        // A curl that writes another file and keeps the address that it got.
        let curl = bin.join("curl");
        std::fs::write(&curl, "#!/bin/sh\necho \"$2\" >> \"$(dirname \"$0\")/asked\"\necho wrong > \"$4\"\n").unwrap();
        std::fs::set_permissions(&curl, std::fs::Permissions::from_mode(0o755)).unwrap();
        let get = |again| {
            let mut command = command(&models, again).unwrap();
            command.env("PATH", format!("{}:/usr/bin:/bin:/sbin", bin.display()));
            fetch(command, || false, || ())
        };
        get("").unwrap();
        assert!(!bin.join("asked").exists());
        assert!(get(VOICE_MODEL).unwrap_err().to_string().contains("was not installed"));
        assert_eq!(std::fs::read_to_string(models.join(VOICE_MODEL)).unwrap(), "old");
        let asked = std::fs::read_to_string(bin.join("asked")).unwrap();
        assert!(asked.lines().count() == 1 && asked.trim().ends_with(VOICE_MODEL), "{asked}");
        std::fs::remove_dir_all(&top).unwrap();
    }

    #[test]
    fn the_size_counts_the_download_and_not_the_unpacked_model() {
        let folder = std::env::temp_dir().join(format!("crewdy-models-{}", std::process::id()));
        std::fs::create_dir_all(folder.join(".new.a1/unpacked")).unwrap();
        for (file, size) in [("silero_vad.onnx", 5), (".new.a1/speech.tar.bz2", 7), (".new.a1/unpacked/big.onnx", 100)] {
            std::fs::write(folder.join(file), vec![0; size]).unwrap();
        }
        assert_eq!((done(&folder), coming(&folder)), (12, 7));
        std::fs::create_dir_all(folder.join(SPEECH_MODEL)).unwrap();
        assert_eq!(done(&folder), 12 + ARCHIVE);
        assert_eq!(done(&folder.join("none")), 0);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
