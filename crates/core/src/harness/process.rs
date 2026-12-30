//! Finds, starts, and stops the agent programs. Each agent gets its own process group, so Stop ends the commands
//! that the agent started too.

use super::Halt;
use crate::platform;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// How often a running turn looks at its `Stop`.
const TICK: Duration = Duration::from_millis(50);
/// An agent that got a stop signal has this long to end by itself.
const GRACE: Duration = Duration::from_millis(250);
/// An agent that is done has this long to save its session.
const GOODBYE: Duration = Duration::from_secs(2);
/// The longest error text that Crewdy keeps from an agent.
const ERROR_LIMIT: u64 = 4_000;
/// The longest message of an agent or an app. One with a picture in it can be some megabytes long.
const LINE_LIMIT: u64 = 16_000_000;
/// A program that writes more than this before Crewdy reads it must wait.
const QUEUE_LIMIT: usize = 32_000_000;
/// What a line costs in the queue besides its text.
const LINE_COST: usize = 64;
/// A status command that takes longer than this counts as failed.
const CHECK_LIMIT: Duration = Duration::from_secs(15);

/// What a program of an app, or an agent, gets from Crewdy's own environment.
const KEPT: [&str; 7] = ["HOME", "USER", "LOGNAME", "SHELL", "LANG", "TMPDIR", "XDG_RUNTIME_DIR"];
/// What only an agent gets: its own settings folder, the way to the network, and on Linux the way to the key store and
/// to a browser for a sign-in. The commands of an agent can read all of this, so a key must not be in it. An agent
/// that sees a provider key would also bill the key and not the plan.
const KEPT_BY_AGENTS: [&str; 22] = [
    "TERM", "TZ", "CLAUDE_CONFIG_DIR", "CODEX_HOME", "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY", "http_proxy",
    "https_proxy", "all_proxy", "no_proxy", "SSL_CERT_FILE", "SSL_CERT_DIR", "NODE_EXTRA_CA_CERTS",
    "DBUS_SESSION_BUS_ADDRESS", "DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY", "BROWSER", "KDE_SESSION_VERSION",
    "__CF_USER_TEXT_ENCODING",
];

const RUN: u8 = 0;
const PAUSE: u8 = 1;
const STOP: u8 = 2;

/// Tells a running turn to end.
#[derive(Default)]
pub struct Stop(AtomicU8);

impl Stop {
    /// Ends the turn at once.
    pub fn stop(&self) {
        self.0.store(STOP, Ordering::Relaxed);
    }

    /// Ends the turn after its current step.
    pub fn pause(&self) {
        let _ = self.0.compare_exchange(RUN, PAUSE, Ordering::Relaxed, Ordering::Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::Relaxed) == STOP
    }

    /// Call this between two steps of a turn.
    pub fn check(&self) -> Result<(), Halt> {
        match self.0.load(Ordering::Relaxed) {
            RUN => Ok(()),
            PAUSE => Err(Halt::Paused),
            _ => Err(Halt::Stopped),
        }
    }
}

/// The folders that hold programs: the PATH, then the usual install folders. An app from the Dock has a short PATH.
fn folders() -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> =
        std::env::var_os("PATH").map(|path| std::env::split_paths(&path).collect()).unwrap_or_default();
    folders.retain(|folder| !platform::in_mount(folder));
    if let Some(home) = std::env::home_dir() {
        folders.extend([".local/bin", ".bun/bin", ".volta/bin", ".npm-global/bin", ".cargo/bin"].map(|f| home.join(f)));
        // Node versions from nvm, newest first.
        let mut nodes: Vec<PathBuf> = std::fs::read_dir(home.join(".nvm/versions/node"))
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path().join("bin")))
            .collect();
        nodes.sort_by_key(|path| std::cmp::Reverse(node_version(path)));
        folders.extend(nodes);
    }
    folders.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"].map(PathBuf::from));
    folders
}

/// The numbers in a path such as `…/node/v24.15.0/bin`.
fn node_version(bin: &Path) -> Vec<u32> {
    let version = bin.parent().and_then(Path::file_name).and_then(|name| name.to_str()).unwrap_or_default();
    version.trim_start_matches('v').split('.').filter_map(|n| n.parse().ok()).collect()
}

pub fn find(program: &str) -> Option<PathBuf> {
    folders().into_iter().map(|folder| folder.join(program)).find(|path| path.is_file())
}

fn is_kept_by_agents(name: &str) -> bool {
    KEPT.contains(&name) || KEPT_BY_AGENTS.contains(&name) || name.starts_with("LC_") || name.starts_with("XDG_")
}

/// A command for an agent. Its folder goes on the PATH, because an agent from npm needs the `node` next to it.
pub fn command(program: &Path) -> Command {
    let mut command = platform::command(program);
    for (name, _) in std::env::vars_os() {
        if !name.to_str().is_some_and(is_kept_by_agents) {
            command.env_remove(name);
        }
    }
    let own = program.parent().map(Path::to_path_buf);
    if let Ok(path) = std::env::join_paths(own.into_iter().chain(folders())) {
        command.env("PATH", path);
    }
    command
}

/// A command for the program of an app. It gets only the names that a program needs to run, so no key in Crewdy's own
/// environment reaches it.
pub fn plain_command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.env_clear().envs(std::env::vars_os().filter(|(name, _)| KEPT.iter().any(|kept| name == kept)));
    if let Ok(path) = std::env::join_paths(folders()) {
        command.env("PATH", path);
    }
    command
}

/// Runs a short status command. None when it fails to start or takes too long.
pub fn output(mut command: Command) -> Option<(bool, String)> {
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().ok()?;
    let (out, err) = (child.stdout.take()?, child.stderr.take()?);
    let read = |mut pipe: Box<dyn Read + Send>| {
        thread::spawn(move || {
            let mut text = String::new();
            let _ = pipe.read_to_string(&mut text);
            text
        })
    };
    let (out, err) = (read(Box::new(out)), read(Box::new(err)));
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let text = out.join().unwrap_or_default() + &err.join().unwrap_or_default();
                return Some((status.success(), text));
            }
            Ok(None) if start.elapsed() < CHECK_LIMIT => thread::sleep(TICK),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// A running agent that talks in JSON lines.
pub struct Agent {
    child: Child,
    input: Option<ChildStdin>,
    lines: Receiver<String>,
    /// The size of the lines that wait.
    held: Arc<AtomicUsize>,
    errors: Arc<Mutex<String>>,
}

impl Agent {
    pub fn start(mut command: Command, folder: &Path) -> Result<Self, Halt> {
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command
            .current_dir(folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let (out, err) = (child.stdout.take().ok_or("no output")?, child.stderr.take().ok_or("no error output")?);
        let errors = Arc::new(Mutex::new(String::new()));
        let held = Arc::new(AtomicUsize::new(0));
        let (sender, lines) = channel();
        let (size, problem) = (held.clone(), errors.clone());
        thread::spawn(move || {
            let mut out = BufReader::new(out);
            loop {
                let mut line = Vec::new();
                if !out.by_ref().take(LINE_LIMIT).read_until(b'\n', &mut line).is_ok_and(|length| length > 0) {
                    break;
                }
                if line.len() as u64 == LINE_LIMIT && !line.ends_with(b"\n") {
                    *problem.lock().unwrap() = "it sent a message that is too long".into();
                    break;
                }
                while size.load(Ordering::Relaxed) > QUEUE_LIMIT {
                    // Only this thread still has the size, so nobody reads the lines any more.
                    if Arc::strong_count(&size) == 1 {
                        return;
                    }
                    thread::sleep(TICK);
                }
                let line = String::from_utf8_lossy(&line).into_owned();
                size.fetch_add(line.len() + LINE_COST, Ordering::Relaxed);
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        let kept = errors.clone();
        thread::spawn(move || {
            let mut err = BufReader::new(err);
            let mut text = Vec::new();
            let _ = err.by_ref().take(ERROR_LIMIT).read_to_end(&mut text);
            *kept.lock().unwrap() = String::from_utf8_lossy(&text).trim().into();
            // An agent that writes to a closed pipe can stop, so read the rest too.
            let _ = std::io::copy(&mut err, &mut std::io::sink());
        });
        Ok(Self { input: child.stdin.take(), child, lines, held, errors })
    }

    pub fn send(&mut self, message: &Value) -> Result<(), Halt> {
        let input = self.input.as_mut().ok_or("the agent is closed")?;
        // A write to an agent that ended fails. Its own error says more than "broken pipe".
        if writeln!(input, "{message}").and_then(|()| input.flush()).is_err() {
            return Err(self.ended());
        }
        Ok(())
    }

    /// The next message, or a `Halt` when the person stopped the turn or the agent ended.
    pub fn next(&mut self, stop: &Stop) -> Result<Value, Halt> {
        loop {
            if stop.is_stopped() {
                return Err(Halt::Stopped);
            }
            if let Some(message) = self.poll(TICK)? {
                return Ok(message);
            }
        }
    }

    /// The next message, or none when it does not come in time.
    pub fn poll(&mut self, limit: Duration) -> Result<Option<Value>, Halt> {
        match self.lines.recv_timeout(limit) {
            // An agent can print a line that is not JSON, such as an update notice.
            Ok(line) => {
                self.held.fetch_sub(line.len() + LINE_COST, Ordering::Relaxed);
                Ok(serde_json::from_str(&line).ok())
            }
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(self.ended()),
        }
    }

    fn ended(&mut self) -> Halt {
        // The error text can come a moment after the output closes.
        thread::sleep(TICK);
        let errors = self.errors.lock().unwrap().clone();
        let last = errors.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("it gave no reason");
        Halt::Failed(format!("The agent stopped before it answered: {last}"))
    }

    /// Closes the input after a full answer and waits a moment, so the agent saves its session.
    pub fn finish(mut self) {
        self.input = None;
        let start = Instant::now();
        while start.elapsed() < GOODBYE && matches!(self.child.try_wait(), Ok(None)) {
            thread::sleep(TICK);
        }
    }
}

/// Sends some messages to an agent, and returns what `find` takes from its answers. It runs no turn.
pub fn ask_once(command: Command, messages: &[Value], find: impl Fn(&Value) -> Option<Value>) -> Result<Value, Halt> {
    let mut agent = Agent::start(command, &std::env::temp_dir())?;
    for message in messages {
        agent.send(message)?;
    }
    let start = Instant::now();
    while start.elapsed() < CHECK_LIMIT {
        if let Some(found) = agent.poll(TICK)?.as_ref().and_then(&find) {
            return Ok(found);
        }
    }
    Err("The agent did not answer in time".into())
}

/// Sends a signal to a process and to all that it started.
pub fn signal(group: u32, name: &str) {
    let _ = platform::command("/bin/kill").args([name, "--", &format!("-{group}")]).stderr(Stdio::null()).status();
}

/// Asks a program and its whole group to end, then forces it. The program must lead its own group.
pub fn end(child: &mut Child) {
    let group = child.id();
    signal(group, "-TERM");
    let start = Instant::now();
    while start.elapsed() < GRACE && matches!(child.try_wait(), Ok(None)) {
        thread::sleep(TICK);
    }
    signal(group, "-KILL");
    let _ = child.wait();
}

impl Drop for Agent {
    fn drop(&mut self) {
        end(&mut self.child);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shell(script: &str) -> Agent {
        let mut command = command(Path::new("/bin/sh"));
        command.args(["-c", script]);
        Agent::start(command, &std::env::temp_dir()).unwrap()
    }

    #[test]
    fn an_agent_talks_in_json_lines_and_other_lines_are_skipped() {
        let mut agent = shell("echo update available; read line; echo \"$line\"");
        agent.send(&json!({"a": 1})).unwrap();
        assert_eq!(agent.next(&Stop::default()).unwrap(), json!({"a": 1}));
    }

    #[test]
    fn an_agent_gets_no_key_from_the_environment() {
        for name in ["HOME", "LC_ALL", "XDG_DATA_DIRS", "CODEX_HOME", "HTTPS_PROXY"] {
            assert!(is_kept_by_agents(name), "{name}");
        }
        for name in ["ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "GH_TOKEN", "AWS_SECRET_ACCESS_KEY", "SSH_AUTH_SOCK", "CLAUDECODE"] {
            assert!(!is_kept_by_agents(name), "{name}");
        }
        // Cargo gives this name to each test, and no agent needs it.
        assert!(std::env::var_os("CARGO_PKG_NAME").is_some());
        let mut agent = shell("printf '\"%s%s\"\\n' \"$CARGO_PKG_NAME\" \"${HOME:+home}\"");
        assert_eq!(agent.next(&Stop::default()).unwrap(), json!("home"));
    }

    #[test]
    fn a_program_that_writes_too_much_waits_or_ends() {
        let mut agent = shell("head -c 17000000 /dev/zero | tr '\\0' x; sleep 60");
        let error = agent.next(&Stop::default()).unwrap_err().reason();
        assert!(error.contains("too long"), "{error}");
        // 1,000,000 bytes on each line, with no end.
        let mut agent = shell("line=$(head -c 1000000 /dev/zero | tr '\\0' 1); while :; do echo $line; done");
        let start = Instant::now();
        while agent.held.load(Ordering::Relaxed) <= QUEUE_LIMIT && start.elapsed() < Duration::from_secs(30) {
            thread::sleep(TICK);
        }
        thread::sleep(TICK * 4);
        let full = agent.held.load(Ordering::Relaxed);
        assert!(full > QUEUE_LIMIT && full < QUEUE_LIMIT + 2_000_000, "{full}");
        agent.poll(Duration::from_secs(1)).unwrap();
    }

    #[test]
    fn an_agent_that_ends_gives_its_last_error_line() {
        let mut agent = shell("echo first >&2; echo 'no such model' >&2; exit 1");
        let Err(Halt::Failed(error)) = agent.next(&Stop::default()) else { panic!("it ran on") };
        assert!(error.contains("no such model"), "{error}");
    }

    #[test]
    fn stop_ends_the_agent_and_its_commands_within_a_second() {
        let mark = std::env::temp_dir().join(format!("crewdy-stop-{}", std::process::id()));
        let _ = std::fs::remove_file(&mark);
        let mut agent = shell(&format!("(sleep 1; touch '{}') & wait", mark.display()));
        let stop = Stop::default();
        stop.stop();
        let start = Instant::now();
        assert_eq!(agent.next(&stop), Err(Halt::Stopped));
        drop(agent);
        assert!(start.elapsed() < Duration::from_secs(1));
        thread::sleep(Duration::from_millis(1_200));
        assert!(!mark.exists(), "a command of the agent ran on");
    }

    #[test]
    fn a_pause_waits_for_the_step_and_a_stop_wins() {
        let stop = Stop::default();
        stop.pause();
        assert!(!stop.is_stopped());
        assert_eq!(stop.check(), Err(Halt::Paused));
        stop.stop();
        stop.pause();
        assert_eq!(stop.check(), Err(Halt::Stopped));
    }

    #[test]
    fn node_versions_sort_by_number() {
        let version = |v: &str| node_version(Path::new("/x/node").join(v).join("bin").as_path());
        assert!(version("v24.1.0") > version("v9.11.2"));
    }
}
