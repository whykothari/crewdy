//! Gets the speech models that wake names need. `scripts/fetch-models.sh` does the work and is a part of the program, so
//! a person who installed a package can get them too.

use crate::api::Crewdy;
use crate::harness::{self, find_program, signal};
use crate::speech::{Engine, SPEECH_MODEL};
use crate::{Result, models_dir, platform};
use crewdy_protocol::ModelsFetch;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

const SCRIPT: &str = include_str!("../../../scripts/fetch-models.sh");
/// The download sizes at the addresses in the script: the archive of the speech model, and all three files.
const ARCHIVE: u64 = 310_414_022;
const TOTAL: u64 = ARCHIVE + 643_854 + 29_596_979;
const LOOK: Duration = Duration::from_millis(250);

fn command(folder: &Path) -> Result<Command> {
    let mut command = platform::command(find_program("bash").ok_or("Crewdy needs bash to get the speech models")?);
    command.args(["-c", SCRIPT, "crewdy"]).arg(folder);
    Ok(command)
}

/// The bytes that are here so far. The script downloads to a folder `.new.…` and moves each part out of it at its end.
fn done(models: &Path) -> u64 {
    let files = |folder: &Path| std::fs::read_dir(folder).into_iter().flatten().flatten().collect::<Vec<_>>();
    let size = |folder: &Path| -> u64 {
        files(folder).iter().filter_map(|file| file.metadata().ok()).filter(|file| file.is_file()).map(|file| file.len()).sum()
    };
    let new = files(models).into_iter().filter(|file| file.file_name().to_string_lossy().starts_with(".new."));
    let archive = if models.join(SPEECH_MODEL).exists() { ARCHIVE } else { 0 };
    size(models) + archive + new.map(|folder| size(&folder.path())).sum::<u64>()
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
    if command(&models_dir())?.status()?.success() { Ok(()) } else { Err("The download stopped. Try again.".into()) }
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
        let command = command(&folder)?;
        self.set_models_fetch(Some(ModelsFetch { total: TOTAL, ..ModelsFetch::default() }));
        thread::spawn(move || {
            let look = || {
                // The archive goes before the model is in its place, so the bar must not go back.
                let before = self.models_fetch.lock().unwrap().as_ref().map_or(0, |fetch| fetch.done);
                self.set_models_fetch(Some(ModelsFetch { done: done(&folder).clamp(before, TOTAL), total: TOTAL, ..ModelsFetch::default() }));
            };
            let result = fetch(command, || self.quiet.is_stopped(), look);
            self.set_models_fetch(result.err().map(|error| ModelsFetch { problem: error.to_string(), ..ModelsFetch::default() }));
        });
        Ok(())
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
    fn the_size_counts_the_download_and_not_the_unpacked_model() {
        let folder = std::env::temp_dir().join(format!("crewdy-models-{}", std::process::id()));
        std::fs::create_dir_all(folder.join(".new.a1/unpacked")).unwrap();
        for (file, size) in [("silero_vad.onnx", 5), (".new.a1/speech.tar.bz2", 7), (".new.a1/unpacked/big.onnx", 100)] {
            std::fs::write(folder.join(file), vec![0; size]).unwrap();
        }
        assert_eq!(done(&folder), 12);
        std::fs::create_dir_all(folder.join(SPEECH_MODEL)).unwrap();
        assert_eq!(done(&folder), 12 + ARCHIVE);
        assert_eq!(done(&folder.join("none")), 0);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
