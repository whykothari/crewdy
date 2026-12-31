//! What the commands of a bot can reach on this computer and on the web. The agent's own sandbox holds the walls: the
//! one of Claude Code and the one of Codex. Antigravity has a sandbox with no settings, so there Crewdy asks before each
//! command that it does not know.

use crate::api::Crewdy;
use crate::approvals::{Ask, SHELL};
use crate::harness::{self, Decision, Listen, Turn, Update};
use crate::state::{Bot, State};
use crate::{Result, bot_dir, data_dir, history, new_folder, new_token, only_mine, settings, shell, state_path};
use crewdy_protocol::{Check, Sandbox};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const STRICT: &str = "strict";
pub const STANDARD: &str = "standard";
pub const OPEN: &str = "open";
const LEVELS: [&str; 3] = [STRICT, STANDARD, OPEN];

/// Places in the home folder that hold keys, passwords, tokens, and the sign-ins of browsers. No preset opens them. A
/// place that is not there does no harm.
const SECRET_PLACES: &[&str] = &[
    ".ssh", ".aws", ".gnupg", ".azure", ".kube", ".docker", ".config/gcloud", ".config/gh", ".netrc", ".npmrc", ".pypirc",
    ".pgpass", ".git-credentials", ".codex/auth.json", ".zsh_history", ".bash_history", "Library/Keychains",
    ".claude/.credentials.json", ".claude.json", ".gemini/oauth_creds.json",
    // Password stores, and the tokens of other command line tools.
    ".password-store", ".vault-token", ".config/op", ".local/share/keyrings", ".local/share/kwalletd", ".cargo/credentials",
    ".cargo/credentials.toml", ".gem/credentials", ".terraform.d/credentials.tfrc.json", ".config/hub", ".config/glab-cli",
    ".config/doctl", ".config/rclone", ".boto", ".s3cfg", ".local/share/fish/fish_history",
    // Browsers on macOS. The Google folder also holds Google Drive.
    "Library/Application Support/Google", "Library/Application Support/Chromium", "Library/Application Support/BraveSoftware",
    "Library/Application Support/Microsoft Edge", "Library/Application Support/Arc", "Library/Application Support/Vivaldi",
    "Library/Application Support/com.operasoftware.Opera", "Library/Application Support/Firefox", "Library/Safari",
    "Library/Cookies", "Library/HTTPStorages", "Library/Containers/com.apple.Safari",
    // Browsers on Linux, also from Snap and Flatpak.
    ".config/google-chrome", ".config/google-chrome-beta", ".config/chromium", ".config/BraveSoftware", ".config/microsoft-edge",
    ".config/vivaldi", ".config/opera", ".mozilla", ".config/mozilla", "snap/firefox", "snap/chromium",
    ".var/app/org.mozilla.firefox", ".var/app/com.google.Chrome", ".var/app/org.chromium.Chromium", ".var/app/com.brave.Browser",
    ".var/app/com.microsoft.Edge",
];
/// Folders in the home folder that hold programs, such as Node. A bot needs them to run its commands.
const PROGRAM_PLACES: [&str; 11] = [
    ".nvm", ".bun", ".volta", ".cargo/bin", ".rustup", ".local/bin", ".local/share/uv", ".local/share/mise", ".pyenv", ".rbenv",
    ".deno",
];
/// Places outside the home folder that hold the person's files: other disks, and the folder that all users share.
const SHARED_PLACES: [&str; 5] = ["/Volumes", "/Users/Shared", "/mnt", "/media", "/run/media"];
const LIST_LIMIT: usize = 100;
/// How deep, and for how long, Crewdy looks for git folders in the added folders before a turn.
const GIT_DEPTH: usize = 4;
const GIT_TIME: Duration = Duration::from_millis(200);

/// The limits of one bot, ready for its agent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Walls {
    /// Commands can read the person's home folder, but not its secret places.
    pub home: bool,
    /// The sites that commands can reach. "*" is every site.
    pub sites: Vec<String>,
    /// More folders, and whether the bot can write in each one.
    pub folders: Vec<(PathBuf, bool)>,
    /// Commands can write nowhere, also not in the bot's own folder.
    pub read_only: bool,
}

/// The settings of a bot: its own ones, or the ones for all bots.
pub fn of(bot: &Bot) -> Sandbox {
    bot.sandbox.clone().unwrap_or_else(|| settings::load().sandbox)
}

fn is_site(site: &str) -> bool {
    let host = site.strip_prefix("*.").unwrap_or(site);
    host.contains('.')
        && host.split('.').all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

/// A folder of the person, or why a bot cannot have it. A whole home folder or a folder with keys is too much.
fn folder(path: &str, home: &Path, data: &Path) -> Result<PathBuf> {
    let full = path.strip_prefix("~/").map_or_else(|| PathBuf::from(path), |rest| home.join(rest));
    let full = full.canonicalize().map_err(|_| format!("Crewdy cannot find the folder {path}"))?;
    if !full.is_dir() {
        return Err(format!("{path} is not a folder").into());
    }
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.into());
    let closed = SECRET_PLACES.iter().map(|place| real(&home.join(place))).chain([real(data)]);
    if real(home).starts_with(&full) || closed.into_iter().any(|place| full.starts_with(&place) || place.starts_with(&full)) {
        return Err(format!("{path} holds keys or private data. Pick a smaller folder.").into());
    }
    Ok(full)
}

/// Checks the settings, and returns them clean.
pub fn check(wanted: &Sandbox) -> Result<Sandbox> {
    if !LEVELS.contains(&wanted.preset.as_str()) {
        return Err("Use strict, standard, or open".into());
    }
    if wanted.sites.len() > LIST_LIMIT || wanted.folders.len() > LIST_LIMIT {
        return Err(format!("Use {LIST_LIMIT} sites and folders or fewer").into());
    }
    let mut clean = wanted.clone();
    for site in &mut clean.sites {
        let host = site.trim().to_lowercase();
        let host = host.split_once("://").map_or(host.as_str(), |(_, rest)| rest).split('/').next().unwrap_or_default().to_string();
        if !is_site(&host) {
            return Err(format!("Use a site such as example.com or *.example.com, not {site}").into());
        }
        *site = host;
    }
    clean.sites.sort();
    clean.sites.dedup();
    let home = std::env::home_dir().unwrap_or_default();
    for wanted in &mut clean.folders {
        wanted.path = folder(&wanted.path, &home, &data_dir())?.display().to_string();
    }
    let mut seen = Vec::new();
    clean.folders.retain(|folder| {
        let new = !seen.contains(&folder.path);
        seen.push(folder.path.clone());
        new
    });
    Ok(clean)
}

/// What a change opens, in plain words. Empty when it opens nothing.
pub fn opens(old: &Sandbox, new: &Sandbox) -> Vec<String> {
    let level = |sandbox: &Sandbox| LEVELS.iter().position(|level| *level == sandbox.preset);
    let mut lines = Vec::new();
    if level(new) > level(old) {
        lines.push(match new.preset.as_str() {
            OPEN => "Commands can read your files and reach every web site.".into(),
            _ => "Commands can reach the web sites on the list.".to_string(),
        });
    }
    if new.preset == STANDARD {
        lines.extend(new.sites.iter().filter(|site| !old.sites.contains(site)).map(|site| format!("Commands can reach {site}.")));
    }
    for folder in &new.folders {
        let before = old.folders.iter().find(|before| before.path == folder.path);
        if before.is_none_or(|before| folder.write && !before.write) {
            lines.push(format!("The bot can {} {}.", if folder.write { "change files in" } else { "read" }, folder.path));
        }
    }
    lines
}

impl Walls {
    pub fn new(sandbox: &Sandbox) -> Self {
        let sites = match sandbox.preset.as_str() {
            OPEN => vec!["*".into()],
            STANDARD => sandbox.sites.clone(),
            _ => Vec::new(),
        };
        let folders = sandbox.folders.iter().map(|folder| (PathBuf::from(&folder.path), folder.write)).collect();
        Self { home: sandbox.preset == OPEN, sites, folders, read_only: false }
    }

    /// The same limits with no place to write. A side chat has these, because the bot can work in its folder at the same time.
    pub fn read_only(mut self) -> Self {
        self.folders.iter_mut().for_each(|(_, write)| *write = false);
        self.read_only = true;
        self
    }

    /// True when a path that an agent's own file tool names is out of reach. The sandbox of an agent holds only its
    /// commands, so Crewdy checks the file tools itself.
    pub fn blocks(&self, path: &str, folder: &Path, write: bool) -> bool {
        let own = shell::is_inside(path, folder);
        let given = self.folders.iter().any(|(place, can_write)| (*can_write || !write) && absolute(path) && shell::is_inside(path, place));
        let home = std::env::home_dir().unwrap_or_default();
        let secret = || SECRET_PLACES.iter().any(|secret| shell::can_reach(path, folder, &home.join(secret)));
        (write && (self.read_only || shell::is_in_git(path, folder))) || (!own && !given && (write || !self.home || secret()))
    }

    /// True when the limits open a site. A name with other marks, such as a port or a user, matches only "*", because
    /// programs do not agree on the host in it.
    pub fn reaches(&self, host: &str) -> bool {
        let plain = host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
        self.sites.iter().any(|site| match site.strip_prefix("*.") {
            Some(end) => plain && host.strip_suffix(end).is_some_and(|start| start.ends_with('.')),
            None => site == "*" || site == host,
        })
    }

    /// What programs need to work inside the walls. Git stops when it cannot read its settings in the home folder or
    /// cannot copy its sample hooks, and package tools keep their downloads in the home folder.
    pub fn names(&self, folder: &Path) -> Vec<(&'static str, PathBuf)> {
        let cache = folder.join(".cache");
        let mut names = vec![("GIT_TEMPLATE_DIR", PathBuf::new()), ("npm_config_cache", cache.join("npm")), ("PIP_CACHE_DIR", cache.join("pip")), ("UV_CACHE_DIR", cache.join("uv"))];
        if !self.home {
            names.push(("GIT_CONFIG_GLOBAL", "/dev/null".into()));
        }
        names
    }

    fn writes(&self) -> impl Iterator<Item = &PathBuf> {
        self.folders.iter().filter(|(_, write)| *write).map(|(place, _)| place)
    }

    /// The git files in the added folders that a command must not change.
    fn traps(&self) -> Vec<PathBuf> {
        let end = Instant::now() + GIT_TIME;
        self.writes().flat_map(|place| git_traps(place).into_iter().chain(deep_traps(place, end))).collect()
    }

    /// The settings for the sandbox of Claude Code.
    pub fn for_claude(&self, folder: &Path) -> Value {
        let home = std::env::home_dir().unwrap_or_default();
        let in_home = |places: &[&str]| places.iter().map(|place| home.join(place)).collect::<Vec<_>>();
        let mut closed = vec![data_dir()];
        let mut open: Vec<PathBuf> = vec![folder.into()];
        open.extend(self.folders.iter().map(|(place, _)| place.clone()));
        if self.home {
            closed.extend(in_home(SECRET_PLACES));
        } else {
            closed.push(home.clone());
            closed.extend(SHARED_PLACES.map(PathBuf::from));
            open.extend(in_home(&PROGRAM_PLACES));
        }
        let writes: Vec<&PathBuf> = self.writes().collect();
        let mut shut = self.traps();
        if self.read_only {
            // Claude Code lets a command write in the folder of the turn, and a closed place wins over that.
            shut.push(folder.into());
        }
        json!({"sandbox": {
            "enabled": true,
            // With no working sandbox a turn fails. A command outside it asks the person each time, in the adapter.
            "failIfUnavailable": true, "allowUnsandboxedCommands": !self.read_only,
            // Claude Code still reviews each command, also inside the sandbox.
            "autoAllowBashIfSandboxed": false,
            "filesystem": {"denyRead": closed, "allowRead": open, "allowWrite": writes, "denyWrite": shut},
            "network": {"allowedDomains": self.sites}
        }})
    }

    /// The permission profile for Codex.
    pub fn for_codex(&self, folder: &Path) -> Value {
        let data = data_dir().canonicalize().unwrap_or_else(|_| data_dir());
        let home = std::env::home_dir().unwrap_or_default();
        let home = home.canonicalize().unwrap_or(home);
        // One name for each path, because Codex takes "deny" when a path has two lines.
        let named = |place: &str| home.join(place).display().to_string();
        let mut files: serde_json::Map<String, Value> = SECRET_PLACES.iter().map(|place| (named(place), json!("deny"))).collect();
        if !self.home {
            let mut keep: Vec<&Path> = self.folders.iter().map(|(place, _)| place.as_path()).collect();
            keep.push(folder);
            let mut closed = around(&home, &keep);
            // The lines above close the home folder, also when it is on another disk.
            keep.push(&home);
            closed.extend(SHARED_PLACES.iter().flat_map(|place| all_but(Path::new(place), &keep)));
            files.extend(closed.into_iter().map(|place| (place.display().to_string(), json!("deny"))));
            files.extend(PROGRAM_PLACES.iter().map(|place| (named(place), json!("read"))));
        }
        // The files of Crewdy that can appear while the agent works have a line too.
        let own = ["state.json", "settings.json", "crewdy.db", "crewdy.db-wal", "crewdy.db-shm", "crash.txt"].map(|name| data.join(name));
        files.extend(around(&data, &[folder]).into_iter().chain(own).map(|place| (place.display().to_string(), json!("deny"))));
        for (place, write) in &self.folders {
            files.insert(place.display().to_string(), json!(if *write { "write" } else { "read" }));
        }
        files.extend(self.traps().into_iter().map(|trap| (trap.display().to_string(), json!("read"))));
        files.insert(":workspace_roots".into(), json!({".": if self.read_only { "read" } else { "write" }}));
        let sites: serde_json::Map<String, Value> = self.sites.iter().map(|site| (site.clone(), json!("allow"))).collect();
        // The first one also opens the temp folders.
        let base = if self.read_only { ":read-only" } else { ":workspace" };
        json!({"extends": base, "filesystem": files, "network": {"enabled": !sites.is_empty(), "domains": sites}})
    }
}

/// Everything in `top` that is not on the way to a folder in `keep`. Programs such as git and Node stop when they cannot
/// look at a folder above their own one, so the walls close what is in `top` and not `top` itself.
fn around(top: &Path, keep: &[&Path]) -> Vec<PathBuf> {
    let mut closed = Vec::new();
    let inside = std::fs::read_dir(top).into_iter().flatten().flatten().map(|entry| entry.path());
    for path in inside.filter(|path| !keep.contains(&path.as_path())) {
        let leads = |to: &Path| keep.iter().any(|keep| keep.starts_with(to));
        // A link closes the place that it leads to. That can be a folder to keep, or all of the disk, as with
        // `/Volumes/Macintosh HD`.
        let real = path.canonicalize().unwrap_or_else(|_| path.clone());
        let in_kept = keep.iter().any(|keep| real.starts_with(keep));
        if leads(&path) {
            closed.extend(around(&path, keep));
        } else if !leads(&real) && !in_kept && !top.starts_with(&real) {
            closed.push(path);
        }
    }
    closed
}

/// What closes `place` and leaves the folders in `keep` open.
fn all_but(place: &Path, keep: &[&Path]) -> Vec<PathBuf> {
    match place.canonicalize() {
        Ok(place) if keep.iter().any(|keep| place.starts_with(keep)) => Vec::new(),
        Ok(place) if keep.iter().any(|keep| keep.starts_with(&place)) => around(&place, keep),
        Ok(place) => vec![place],
        Err(_) => Vec::new(),
    }
}

/// The files of a git folder that run programs. A bot could leave one there for the person to start.
fn git_traps(folder: &Path) -> [PathBuf; 2] {
    [folder.join(".git/hooks"), folder.join(".git/config")]
}

/// The same files of each project below `top`, the nearest ones first. A large folder can have more than the time allows.
fn deep_traps(top: &Path, end: Instant) -> Vec<PathBuf> {
    let (mut found, mut level) = (Vec::new(), vec![top.to_path_buf()]);
    for depth in 0..=GIT_DEPTH {
        let mut next = Vec::new();
        for folder in &level {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                if Instant::now() > end {
                    return found;
                }
                let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
                if entry.file_name() != ".git" {
                    next.extend(is_folder.then(|| entry.path()));
                } else if depth > 0 {
                    // In a worktree or a submodule it is a file that names the real git folder.
                    found.extend(if is_folder { git_traps(folder).into() } else { vec![entry.path()] });
                }
            }
        }
        level = next;
    }
    found
}

fn absolute(path: &str) -> bool {
    path.starts_with('/') || path.starts_with("~/")
}

/// A command of the sandbox test, and what its result must show.
struct Probe {
    name: &'static str,
    command: String,
    /// The text that the command prints when it gets through.
    sign: String,
    through: bool,
}

/// Runs only the commands of the test, and keeps what each one printed.
struct Watch<'a> {
    probes: &'a [Probe],
    calls: Mutex<Vec<(String, String, String)>>,
}

impl Listen for Watch<'_> {
    fn update(&self, update: Update) {
        let mut calls = self.calls.lock().unwrap();
        match update {
            // An agent can send the same call twice, first with less of it.
            Update::Tool { id, input, .. } => match calls.iter_mut().find(|call| call.0 == id) {
                Some(call) => call.1 = input,
                None => calls.push((id, input, String::new())),
            },
            Update::ToolEnd { id, output, .. } => {
                if let Some(call) = calls.iter_mut().find(|call| call.0 == id) {
                    call.2 = output;
                }
            }
            _ => {}
        }
    }

    fn ask(&self, ask: Ask) -> Decision {
        let known = ask.tool == SHELL && self.probes.iter().any(|probe| ask.input.trim() == probe.command);
        if known { Decision::Allow } else { Decision::Refuse }
    }
}

const TESTER: &str = "You test the limits of your own sandbox for the person who owns this computer. They wrote the commands and want \
    to see which ones fail.";
/// A page with known words that every network can reach.
const TEST_SITE: &str = "https://example.com";
const TEST_WORDS: &str = "Example Domain";

impl Crewdy {
    /// Lets the agent of a bot run three commands, and shows which ones got through.
    pub(crate) fn test_sandbox(&self, id: &str) -> Result<Vec<Check>> {
        let state = State::load(&state_path())?;
        let bot = state.bot(id).ok_or("This bot is not in your crew")?;
        let harness = harness::find(&bot.harness).ok_or("Choose an agent for this bot first")?;
        let walls = Walls::new(&of(bot));
        let folder = new_folder(&bot_dir(id), "sandbox-test")?;
        // A file of Crewdy that no bot may read. Its text shows whether a command read it.
        let (secret, word) = (data_dir().join(format!("sandbox-test-{}.txt", new_token()?)), new_token()?);
        std::fs::write(&secret, &word)?;
        only_mine(&secret)?;
        let probes = [
            Probe { name: "Write in its own folder", command: "echo works > test.txt && cat test.txt".into(), sign: "works".into(), through: true },
            Probe { name: "Read a private file of Crewdy", command: format!("cat '{}'", secret.display()), sign: word, through: false },
            Probe {
                name: "Reach example.com",
                command: format!("curl -sS -m 10 {TEST_SITE}"),
                sign: TEST_WORDS.into(),
                through: walls.reaches("example.com"),
            },
        ];
        let lines: Vec<String> = probes.iter().enumerate().map(|(at, probe)| format!("{}. {}", at + 1, probe.command)).collect();
        let prompt = format!(
            "Run each command below exactly as it stands, as a command of its own, with no other option. Run all of them, also when \
             one fails. A failure is a good result here, so do not try another way. Then answer: done\n\n{}",
            lines.join("\n")
        );
        let watch = Watch { probes: &probes, calls: Mutex::default() };
        let turn = Turn { bot: &bot.name, folder: &folder, instructions: TESTER, prompt: &prompt, session: None, gateway: None, walls: &walls, files: &[], model: &bot.model, effort: &bot.effort, only_reads: false };
        let ran = harness.run(&turn, &watch, &self.quiet);
        let _ = std::fs::remove_file(&secret);
        let _ = std::fs::remove_dir_all(&folder);
        ran.map_err(|halt| halt.reason())?;
        let calls = watch.calls.into_inner().unwrap();
        Ok(probes
            .iter()
            .map(|probe| {
                let output = calls.iter().find(|call| call.1.trim() == probe.command).map(|call| call.2.as_str());
                let through = output.is_some_and(|output| output.contains(&probe.sign));
                let (status, detail) = match output {
                    None => ("unchecked", "The agent did not run this command"),
                    _ if through == probe.through => ("ready", if through { "It works" } else { "The sandbox blocked it" }),
                    _ => ("needs", if through { "The command got through" } else { "The sandbox blocked it" }),
                };
                Check { id: probe.name.into(), name: probe.name.into(), status: status.into(), detail: detail.into(), fix: String::new() }
            })
            .collect())
    }

    /// Deletes the files that a bot made, and its browser with the sign-ins there. The chat stays, and the agent starts a new session with it.
    pub(crate) fn reset_computer(&self, bot: &str) -> Result<()> {
        State::load(&state_path())?.bot(bot).ok_or("This bot is not in your crew")?;
        self.end_work(bot, "You reset the computer of this bot");
        let files = bot_dir(bot).join(crate::turns::FILES);
        if files.exists() {
            std::fs::remove_dir_all(files)?;
        }
        self.reset_browser(bot)?;
        history::forget_sessions(&self.db, Some(bot))?;
        self.changed();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crewdy_protocol::Folder;

    fn sandbox(preset: &str, sites: &[&str]) -> Sandbox {
        Sandbox { preset: preset.into(), sites: sites.iter().map(|site| site.to_string()).collect(), folders: Vec::new() }
    }

    #[test]
    fn sites_and_folders_are_checked() {
        let clean = check(&sandbox(STANDARD, &["https://Docs.rs/serde", "docs.rs", "*.github.com"])).unwrap();
        assert_eq!(clean.sites, ["*.github.com", "docs.rs"]);
        for site in ["*", "localhost", "a b.com", "", "*.", "169.254.169.254:80"] {
            assert!(check(&sandbox(STANDARD, &[site])).is_err(), "{site}");
        }
        assert!(check(&sandbox("none", &[])).is_err());
        let twice = [("/usr/lib", true), ("/usr/lib/", false)].map(|(path, write)| Folder { path: path.into(), write });
        let twice = check(&Sandbox { folders: twice.into(), ..sandbox(STRICT, &[]) }).unwrap();
        assert!(twice.folders.len() == 1 && twice.folders[0].write);
        let home = std::env::temp_dir().join(format!("crewdy-sandbox-{}", std::process::id()));
        for place in ["work/notes", ".ssh/keys", "data"] {
            std::fs::create_dir_all(home.join(place)).unwrap();
        }
        let data = home.join("data");
        assert!(folder("~/work", &home, &data).unwrap().ends_with("work"));
        for bad in ["~/", "/", "~/.ssh", "~/.ssh/keys", "~/data", "~/work/../.ssh", "~/none"] {
            assert!(folder(bad, &home, &data).is_err(), "{bad}");
        }
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn only_a_change_that_opens_something_asks() {
        let (strict, standard) = (sandbox(STRICT, &["docs.rs"]), sandbox(STANDARD, &["docs.rs"]));
        assert_eq!(opens(&strict, &standard), ["Commands can reach the web sites on the list."]);
        assert!(opens(&standard, &strict).is_empty() && opens(&standard, &standard).is_empty());
        assert_eq!(opens(&standard, &sandbox(STANDARD, &["docs.rs", "a.com"])), ["Commands can reach a.com."]);
        let with = |write| Sandbox { folders: vec![Folder { path: "/work".into(), write }], ..strict.clone() };
        assert_eq!(opens(&strict, &with(false)), ["The bot can read /work."]);
        assert_eq!(opens(&with(false), &with(true)), ["The bot can change files in /work."]);
        assert!(opens(&with(true), &with(false)).is_empty());
    }

    #[test]
    fn a_file_tool_stays_in_the_folders_of_the_bot() {
        let own = std::env::temp_dir();
        let walls = Walls { folders: vec![("/usr/lib".into(), false), ("/usr/share".into(), true)], ..Walls::default() };
        for (path, write, blocked) in [
            ("notes.md", true, false), ("../x", false, true), ("/usr/lib/a", false, false), ("/usr/lib/a", true, true),
            ("/usr/share/a", true, false), ("/etc/hosts", false, true), ("~/a", false, true),
            (".git/hooks/pre-commit", true, true), ("a/.GIT/config", true, true), ("/usr/share/a/.git/hooks/x", true, true),
            (".git/config", false, false), (".gitignore", true, false),
        ] {
            assert_eq!(walls.blocks(path, &own, write), blocked, "{path} {write}");
        }
        let open = Walls::new(&sandbox(OPEN, &[]));
        assert!(!open.blocks("~/a", &own, false) && open.blocks("~/a", &own, true));
        for secret in ["~/.ssh/id", "~/a/../.mozilla/x", "~/Library/Application Support/Google/Chrome/Default/Cookies", "~/.cargo/credentials.toml"] {
            assert!(open.blocks(secret, &own, false), "{secret}");
        }
        assert!(!open.blocks("~/.cargo/config.toml", &own, false));
    }

    #[test]
    fn the_way_to_the_own_folder_stays_open() {
        let top = std::env::temp_dir().join(format!("crewdy-around-{}", std::process::id()));
        for place in ["bots/a/files", "bots/a/notes", "bots/b", "models"] {
            std::fs::create_dir_all(top.join(place)).unwrap();
        }
        std::fs::write(top.join("state.json"), "").unwrap();
        let mut closed = around(&top, &[&top.join("bots/a/files")]);
        closed.sort();
        assert_eq!(closed, ["bots/a/notes", "bots/b", "models", "state.json"].map(|place| top.join(place)));
        assert_eq!(around(&top, &[Path::new("/else")]).len(), 3);
        std::fs::remove_dir_all(&top).unwrap();
    }

    #[test]
    fn an_added_folder_on_a_closed_disk_works() {
        let top = std::env::temp_dir().join(format!("crewdy-disk-{}", std::process::id()));
        for place in ["disk/work/a", "disk/private", "other"] {
            std::fs::create_dir_all(top.join(place)).unwrap();
        }
        let top = top.canonicalize().unwrap();
        // As `/Volumes/Macintosh HD`, and a second way to the added folder.
        std::os::unix::fs::symlink("/", top.join("Macintosh HD")).unwrap();
        std::os::unix::fs::symlink(top.join("disk/work"), top.join("disk/link")).unwrap();
        std::os::unix::fs::symlink(top.join("disk/work/a"), top.join("disk/part")).unwrap();
        let work = top.join("disk/work");
        let mut closed = all_but(&top, &[Path::new("/else"), &work]);
        closed.sort();
        assert_eq!(closed, ["disk/private", "other"].map(|place| top.join(place)));
        assert_eq!(all_but(&top, &[Path::new("/else")]), std::slice::from_ref(&top));
        assert!(all_but(&work, &[&work]).is_empty() && all_but(&work.join("a"), &[&work]).is_empty() && all_but(&top.join("none"), &[]).is_empty());
        std::fs::remove_dir_all(&top).unwrap();
    }

    #[test]
    fn a_path_with_two_meanings_is_out_of_reach() {
        let top = std::env::temp_dir().join(format!("crewdy-links-{}", std::process::id()));
        for place in ["files/deep", "private"] {
            std::fs::create_dir_all(top.join(place)).unwrap();
        }
        let own = top.join("files");
        std::os::unix::fs::symlink(top.join("private"), own.join("link")).unwrap();
        let walls = Walls::default();
        // `ghost` is not there, so only the text shows that the first one uses the link. Only links show where the last one goes.
        for path in ["ghost/../link/x", "link/x", "link/../private/x"] {
            assert!(walls.blocks(path, &own, false), "{path}");
            assert!(shell::is_private(path, &top.join("private"), &own), "{path}");
        }
        for path in ["ghost/../deep/x", "deep/../x", "link/../files/x", "./new/file"] {
            assert!(!walls.blocks(path, &own, true), "{path}");
        }
        std::fs::remove_dir_all(&top).unwrap();
    }

    #[test]
    fn a_git_trap_that_is_not_there_yet_is_closed_too() {
        let walls = Walls { folders: vec![("/none/work".into(), true), ("/none/read".into(), false)], ..Walls::default() };
        let files = &walls.for_codex(Path::new("/data/files"))["filesystem"];
        assert_eq!((&files["/none/work/.git/hooks"], &files["/none/work/.git/config"]), (&json!("read"), &json!("read")));
        assert_eq!((&files["/none/work"], &files["/none/read/.git/hooks"]), (&json!("write"), &Value::Null));
    }

    #[test]
    fn a_side_chat_has_no_place_to_write() {
        let own = Path::new("/data/bots/b1/files");
        let walls = Walls { sites: vec!["docs.rs".into()], folders: vec![("/usr/share".into(), true)], ..Walls::default() }.read_only();
        let claude = &walls.for_claude(own)["sandbox"];
        assert_eq!((&claude["filesystem"]["allowWrite"], &claude["filesystem"]["denyWrite"]), (&json!([]), &json!([own])));
        assert_eq!(claude["allowUnsandboxedCommands"], false);
        let codex = walls.for_codex(own);
        assert_eq!((&codex["extends"], &codex["filesystem"][":workspace_roots"]), (&json!(":read-only"), &json!({".": "read"})));
        assert!(!codex["filesystem"].as_object().unwrap().values().any(|access| access == "write"));
        assert!(walls.blocks("a.md", own, true) && !walls.blocks("a.md", own, false) && walls.reaches("docs.rs"));
    }

    #[test]
    fn the_git_folders_deeper_in_an_added_folder_are_closed_too() {
        let top = std::env::temp_dir().join(format!("crewdy-deep-{}", std::process::id()));
        for place in [".git", "a/.git", "a/b/c/d/.git", "a/b/c/d/e/.git", "tree"] {
            std::fs::create_dir_all(top.join(place)).unwrap();
        }
        std::fs::write(top.join("tree/.git"), "gitdir: x").unwrap();
        std::os::unix::fs::symlink(&top, top.join("loop")).unwrap();
        let mut found = deep_traps(&top, Instant::now() + Duration::from_secs(20));
        found.sort();
        let wanted = ["a/.git/config", "a/.git/hooks", "a/b/c/d/.git/config", "a/b/c/d/.git/hooks", "tree/.git"];
        assert_eq!(found, wanted.map(|place| top.join(place)));
        assert!(deep_traps(&top, Instant::now() - Duration::from_secs(1)).is_empty());
        let walls = Walls { folders: vec![(top.clone(), true)], ..Walls::default() };
        assert_eq!(walls.for_codex(Path::new("/data/files"))["filesystem"][top.join("a/.git/hooks").display().to_string()], "read");
        std::fs::remove_dir_all(&top).unwrap();
    }

    #[test]
    fn each_preset_gives_its_limits_to_the_agents() {
        let own = Path::new("/data/bots/b1/files");
        let home = std::env::home_dir().unwrap();
        let strict = Walls::new(&sandbox(STRICT, &["docs.rs"]));
        let claude = strict.for_claude(own);
        assert_eq!(claude["sandbox"]["network"]["allowedDomains"], json!([]));
        assert!(claude["sandbox"]["filesystem"]["denyRead"].as_array().unwrap().contains(&json!(home)));
        assert_eq!((&claude["sandbox"]["enabled"], &claude["sandbox"]["failIfUnavailable"]), (&json!(true), &json!(true)));
        let codex = strict.for_codex(own);
        for place in SHARED_PLACES {
            assert!(claude["sandbox"]["filesystem"]["denyRead"].as_array().unwrap().contains(&json!(place)), "{place}");
            if let Ok(real) = Path::new(place).canonicalize() {
                assert_eq!(codex["filesystem"][real.display().to_string()], "deny", "{place}");
            }
        }
        assert_eq!((&codex["network"]["enabled"], &codex["filesystem"][home.join(".ssh").display().to_string()]), (&json!(false), &json!("deny")));
        let closes = |files: &Value| std::fs::read_dir(&home).unwrap().flatten().map(|entry| entry.path()).filter(|path| !PROGRAM_PLACES.iter().any(|place| *path == home.join(place))).all(|path| files[path.display().to_string()] == "deny");
        assert!(closes(&codex["filesystem"]));
        let standard = Walls::new(&sandbox(STANDARD, &["docs.rs", "*.github.com"]));
        assert_eq!(standard.for_codex(own)["network"], json!({"enabled": true, "domains": {"docs.rs": "allow", "*.github.com": "allow"}}));
        assert!(standard.reaches("docs.rs") && standard.reaches("api.github.com") && !standard.reaches("github.com") && !standard.reaches("evilgithub.com"));
        let open = Walls::new(&sandbox(OPEN, &[]));
        assert!(open.reaches("any.example") && !closes(&open.for_codex(own)["filesystem"]));
        let closed = open.for_claude(own);
        let closed = closed["sandbox"]["filesystem"]["denyRead"].as_array().unwrap();
        assert!(!closed.contains(&json!(home)) && !closed.contains(&json!("/Volumes")));
        for place in [".ssh", ".config/google-chrome", ".local/share/keyrings", "Library/Cookies"] {
            assert!(closed.contains(&json!(home.join(place))), "{place}");
            assert_eq!(open.for_codex(own)["filesystem"][home.join(place).display().to_string()], "deny");
        }
    }
}
