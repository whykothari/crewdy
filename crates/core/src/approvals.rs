//! Decides which actions need the person, and holds the ones that wait. A money, password, delete, or message action
//! always asks, and no rule can change that. An approval is for one action with its exact input. It works once and
//! expires.

use crate::Result;
use crate::db::Db;
use crate::harness::Stop;
use crate::redact::redact;
use crate::sandbox::Walls;
use crate::{browser, drafts, forms, outgoing, shell};
use crate::state::now;
use crewdy_protocol::{Approval, Rule};
use rusqlite::params;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// How long an approval waits for the person.
const WAIT_SECONDS: u64 = 30 * 60;
/// How long it waits when the person is away and wants the stricter rules.
pub const AWAY_SECONDS: u64 = 12 * 60 * 60;
const TICK: Duration = Duration::from_millis(100);
pub const LEVELS: [&str; 3] = ["allow", "ask", "never"];

pub const SHELL: &str = "Shell";
pub const EDIT: &str = "Edit files";
const FETCH: &str = "WebFetch";
const READ: &str = "Read";
/// The tools that open a web address. A rule for one holds a site.
const OPENS: [&str; 2] = [FETCH, browser::OPEN];
/// The longest action that a rule can hold.
const RULE_LIMIT: usize = 500;

/// One action that an agent wants to take.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ask {
    /// The agent's ID of the tool call.
    pub call: String,
    /// The tool, such as "Shell".
    pub tool: String,
    /// The exact input: the command, the file, or the address.
    pub input: String,
    /// The files that the action names, when the tool is not the shell.
    pub paths: Vec<String>,
    /// The agent's own review, or its sandbox, sent this action to the person.
    pub flagged: bool,
    /// What the action does, when the agent or the gateway knows it: "delete", "message", "money", or "password".
    pub kind: Option<&'static str>,
    /// The line for the card, or empty for the usual one of the tool.
    pub title: String,
    /// The tool belongs to Crewdy, and the gateway checks each call itself.
    pub own: bool,
    /// The agent reviews the action itself after Crewdy lets it through. An agent that has only a sandbox does not.
    pub reviewed: bool,
    /// The input of an app tool that sends something. The person can change it before it goes out.
    pub draft: Option<Value>,
    /// A file that the action makes, for the person to look at before the yes.
    pub file: Option<PathBuf>,
}

/// What Crewdy does with an action before it asks anyone.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// A rule of the person allows it.
    Allow,
    /// The agent's own review or sandbox decides.
    Pass,
    Ask(Option<&'static str>),
    Refuse,
}

/// The longest title and the longest detail, in letters, and the most lines that show in full in the island.
const GLANCE: (usize, usize, usize) = (48, 160, 3);

fn fits_a_glance(approval: &Approval) -> bool {
    let (title, detail, lines) = GLANCE;
    approval.sensitive.is_none()
        && !approval.has_file
        && approval.warnings.is_empty()
        && approval.title.chars().count() <= title
        && approval.detail.chars().count() <= detail
        && approval.detail.lines().count() <= lines
}

/// "delete", "message", "money", "password", or none for a routine action.
fn sensitive(ask: &Ask, data: &Path, folder: &Path) -> Option<&'static str> {
    if ask.kind.is_some() {
        return ask.kind;
    }
    match ask.tool.as_str() {
        SHELL => shell::kind(&ask.input).or_else(|| shell::reaches(&ask.input, data, folder).then_some("password")),
        // A web search for ".env" reads no file.
        "WebSearch" | "Web search" => None,
        tool => {
            // The text of an edit can speak about any file, so only its paths count.
            let named = tool != EDIT && shell::is_secret_path(&ask.input);
            let secret = |path: &String| shell::is_secret_path(path) || shell::is_private(path, data, folder);
            (named || ask.paths.iter().any(secret)).then_some("password")
        }
    }
}

/// The site of a web address in a text.
fn site(input: &str) -> Option<&str> {
    let (_, rest) = input.split_once("://")?;
    rest.split(|c: char| c == '/' || c == '?' || c == '#' || c.is_whitespace()).next().filter(|site| !site.is_empty())
}

/// The rule that "Always allow" makes. It covers exactly this action, or one web site, so it cannot cover a worse one.
/// None when no rule can hold the action: a file change shows other text each time, a page can change behind a button, and
/// a masked key must not be saved.
fn rule_name(ask: &Ask) -> Option<String> {
    let input = ask.input.trim();
    // The gateway asks each time, so a rule for its tools would do nothing.
    if ask.own || [EDIT, browser::ACT].contains(&ask.tool.as_str()) || input.is_empty() || input.len() > RULE_LIMIT || redact(input) != input {
        return None;
    }
    let what = if OPENS.contains(&ask.tool.as_str()) { site(input)? } else { input };
    // A yes to a line in the sandbox is no yes to the same line outside it.
    let place = if ask.flagged && !ask.reviewed { OUTSIDE } else { "" };
    Some(format!("{}{place}: {what}", ask.tool))
}

const OUTSIDE: &str = " (outside the sandbox)";

/// True when a "never" or "ask" rule holds this action. Its text is a tool, or a tool and the start of its input.
fn holds(rule: &str, ask: &Ask) -> bool {
    let Some(rest) = rule.strip_prefix(&ask.tool) else {
        return false;
    };
    let rest = rest.strip_prefix(OUTSIDE).unwrap_or(rest);
    let Some(start) = rest.strip_prefix(": ") else {
        return rest.is_empty();
    };
    let input = ask.input.trim();
    input == start
        || match ask.tool.as_str() {
            SHELL => shell::runs(input, start),
            tool if OPENS.contains(&tool) => site(input) == Some(start),
            _ => false,
        }
}

/// True for a tool that can take text out of this computer, such as a mail tool that the agent has itself. A shell line
/// is a message only when `shell` finds one.
fn can_send(tool: &str, own: bool) -> bool {
    !own && ![SHELL, EDIT, READ, "WebSearch", "Web search"].contains(&tool)
}

/// One plain line for the card.
fn title(ask: &Ask) -> String {
    if !ask.title.is_empty() {
        return ask.title.clone();
    }
    match ask.tool.as_str() {
        SHELL if ask.flagged && !ask.reviewed => "Run a command outside the sandbox".into(),
        SHELL => "Run a command".into(),
        EDIT => "Change files".into(),
        FETCH => "Open a web page".into(),
        READ => "Read a file".into(),
        "create_routine" => "Make a routine".into(),
        "create_tracker" => "Watch a page".into(),
        "pause_routine" => "Resume a routine".into(),
        "forget" => "Forget a memory".into(),
        "create_skill" => "Save a skill".into(),
        "create_bot" => "Make a new bot".into(),
        tool => format!("Use {tool}"),
    }
}

/// Decides about an action of a bot that works in `folder`. `data` is Crewdy's own folder, and `walls` says what else
/// the bot can reach.
pub fn judge(db: &Db, bot: &str, ask: &Ask, data: &Path, folder: &Path, walls: &Walls) -> Result<Verdict> {
    let level = level(db, bot, ask)?;
    if level == Some("never") {
        return Ok(Verdict::Refuse);
    }
    if let Some(kind) = sensitive(ask, data, folder) {
        return Ok(Verdict::Ask(Some(kind)));
    }
    match level {
        Some("ask") => return Ok(Verdict::Ask(None)),
        Some(_) => return Ok(Verdict::Allow),
        None => {}
    }
    // With no review behind it, a command runs only when Crewdy knows that it is harmless.
    let unknown = ask.tool == SHELL && !ask.reviewed && !shell::is_plain(&ask.input, folder);
    let outside = ask.paths.iter().any(|path| walls.blocks(path, folder, ask.tool == EDIT));
    // The sandbox of an agent holds only its commands, so the page reader of an agent needs its own check.
    let far = ask.tool == FETCH && !site(&ask.input).is_some_and(|site| walls.reaches(site));
    Ok(if ask.flagged || unknown || outside || far { Verdict::Ask(None) } else { Verdict::Pass })
}

/// What the rules of the person say about an action: "never", "ask", "allow", or nothing. The strictest one wins.
pub fn level(db: &Db, bot: &str, ask: &Ask) -> Result<Option<&'static str>> {
    let rules = rules(db, Some(bot))?;
    let held = |level: &str| rules.iter().any(|rule| rule.level == level && holds(&rule.tool, ask));
    if let Some(level) = ["never", "ask"].into_iter().find(|level| held(level)) {
        return Ok(Some(level));
    }
    Ok(rule_name(ask).is_some_and(|name| rules.iter().any(|rule| rule.level == "allow" && rule.tool == name)).then_some("allow"))
}

pub fn set_rule(db: &Db, bot: &str, tool: &str, level: &str) -> Result<()> {
    if !LEVELS.contains(&level) {
        return Err("Use allow, ask, or never".into());
    }
    let tool = tool.trim();
    if level == "allow" {
        let Some((_, input)) = tool.split_once(": ") else {
            return Err("A rule can allow one exact action, not a whole tool".into());
        };
        if tool.starts_with(SHELL) && shell::kind(input).is_some() {
            return Err("This action always asks. A rule cannot allow it.".into());
        }
    }
    if tool.is_empty() {
        return Err("Name the tool".into());
    }
    db.conn().execute(
        "INSERT INTO rules (bot, tool, level, created) VALUES (?, ?, ?, ?)
         ON CONFLICT (bot, tool) DO UPDATE SET level = excluded.level",
        params![bot, tool, level, now()],
    )?;
    Ok(())
}

pub fn remove_rule(db: &Db, id: i64) -> Result<()> {
    db.conn().execute("DELETE FROM rules WHERE id = ?", [id])?;
    Ok(())
}

/// Removes the rules for the tools of an app, so another app that gets its ID starts with none.
pub fn remove_rules_of_app(db: &Db, app: &str) -> Result<()> {
    db.conn().execute("DELETE FROM rules WHERE substr(tool, 1, length(?1)) = ?1", [format!("{app}__")])?;
    Ok(())
}

pub fn remove_rules_of(db: &Db, bot: &str) -> Result<()> {
    db.conn().execute("DELETE FROM rules WHERE bot = ?", [bot])?;
    Ok(())
}

pub fn rules(db: &Db, bot: Option<&str>) -> Result<Vec<Rule>> {
    let conn = db.conn();
    let mut query = conn
        .prepare("SELECT id, bot, tool, level, created FROM rules WHERE ?1 IS NULL OR bot = ?1 ORDER BY bot, tool")?;
    let rows = query.query_map([bot], |row| {
        Ok(Rule { id: row.get(0)?, bot: row.get(1)?, tool: row.get(2)?, level: row.get(3)?, created: row.get(4)? })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// What the person chose, or why there is no choice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    Once,
    Always,
    Refuse,
    NoAnswer,
}

/// The person's answer, and the input when they changed it on the card.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub choice: Choice,
    pub changed: Option<Value>,
}

impl Answer {
    const NONE: Self = Self { choice: Choice::NoAnswer, changed: None };
}

/// The file that an action wants the yes for, in a folder of its own. The folder goes when the action waits no more.
struct Held(PathBuf);

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(folder) = self.0.parent()
            && let Err(error) = std::fs::remove_dir_all(folder)
        {
            eprintln!("Crewdy could not delete {}: {error}", folder.display());
        }
    }
}

struct Waiting {
    approval: Approval,
    /// The exact input. The approval shows it with secrets hidden.
    input: String,
    draft: Option<Value>,
    changed: Option<Value>,
    file: Option<Held>,
    choice: Option<Choice>,
}

/// The actions that wait for the person now. They end with the program, because their agent ends too.
#[derive(Default)]
pub struct Approvals {
    waiting: Mutex<Vec<Waiting>>,
    decided: Condvar,
    count: AtomicU64,
}

impl Approvals {
    pub fn list(&self) -> Vec<Approval> {
        self.waiting.lock().unwrap().iter().filter(|w| w.choice.is_none()).map(|w| w.approval.clone()).collect()
    }

    /// Puts an action on the list. The answer comes from `wait`.
    pub fn add(&self, chat: &str, bot: &str, turn: i64, ask: &Ask, kind: Option<&str>, folder: &Path) -> Approval {
        let leaves = kind == Some("message") || can_send(&ask.tool, ask.own);
        let detail = redact(&ask.input);
        let mut warnings = if leaves { outgoing::warnings(&ask.input, folder) } else { Vec::new() };
        let changed = forms::changed(folder, &ask.input);
        // A rule does not hold for a changed form, so the card offers none.
        let can_rule = kind.is_none() && changed.is_empty();
        warnings.extend(changed);
        if ask.file.is_some() && detail != ask.input {
            warnings.push("A value here looks like a secret, so Crewdy hides it. Read it in the file.".into());
        }
        let mut approval = Approval {
            id: format!("a{}", self.count.fetch_add(1, Ordering::Relaxed)),
            chat: chat.into(),
            bot: bot.into(),
            exchange: turn,
            tool: ask.tool.clone(),
            title: title(ask),
            fields: ask.draft.as_ref().map(|draft| drafts::fields(draft, false)).unwrap_or_default(),
            detail: if leaves { outgoing::mask(&detail) } else { detail },
            has_file: ask.file.is_some(),
            sensitive: kind.map(Into::into),
            rule: rule_name(ask).filter(|_| can_rule),
            warnings,
            glance: false,
            created: now(),
            expires: now() + WAIT_SECONDS,
        };
        approval.glance = fits_a_glance(&approval);
        self.waiting.lock().unwrap().push(Waiting { approval: approval.clone(), input: ask.input.clone(), file: ask.file.clone().map(Held), draft: ask.draft.clone(), changed: None, choice: None });
        approval
    }

    /// The approval that a turn asked for before with the same action. An agent calls a gateway tool again to wait longer.
    pub fn same(&self, turn: i64, ask: &Ask) -> Option<Approval> {
        let waiting = self.waiting.lock().unwrap();
        let same = |w: &&Waiting| w.approval.exchange == turn && w.approval.tool == ask.tool && w.input == ask.input && w.file.as_ref().map(|held| &held.0) == ask.file.as_ref();
        waiting.iter().find(same).map(|w| w.approval.clone())
    }

    /// The file of an action that waits.
    pub fn file(&self, id: &str) -> Option<PathBuf> {
        self.waiting.lock().unwrap().iter().find(|w| w.approval.id == id).and_then(|w| w.file.as_ref()).map(|held| held.0.clone())
    }

    /// A turn that ended waits for nothing.
    pub fn drop_turn(&self, turn: i64) {
        self.waiting.lock().unwrap().retain(|w| w.approval.exchange != turn);
        self.decided.notify_all();
    }

    /// Waits for the person. A stop, a pause, or the time limit ends the wait with no answer.
    pub fn wait(&self, approval: &Approval, stop: &Stop) -> Choice {
        self.wait_until(approval, || stop.check().is_err()).map_or_else(
            || {
                self.waiting.lock().unwrap().retain(|w| w.approval.id != approval.id);
                Choice::NoAnswer
            },
            |answer| answer.choice,
        )
    }

    /// Waits until the person answers or until `enough`, which gives none and leaves the approval on the list.
    pub fn wait_until(&self, approval: &Approval, enough: impl Fn() -> bool) -> Option<Answer> {
        let mut waiting = self.waiting.lock().unwrap();
        loop {
            let Some(at) = waiting.iter().position(|w| w.approval.id == approval.id) else {
                return Some(Answer::NONE);
            };
            let late = now() >= waiting[at].approval.expires;
            if let Some(choice) = waiting[at].choice.or(late.then_some(Choice::NoAnswer)) {
                return Some(Answer { choice, changed: waiting.remove(at).changed });
            }
            if enough() {
                return None;
            }
            waiting = self.decided.wait_timeout(waiting, TICK).unwrap().0;
        }
    }

    /// A message that waits, with its exact input.
    pub fn draft(&self, id: &str) -> Option<(Approval, Value)> {
        let waiting = self.waiting.lock().unwrap();
        let found = waiting.iter().find(|w| w.approval.id == id && w.choice.is_none())?;
        Some((found.approval.clone(), found.draft.clone()?))
    }

    /// Shows other warnings on a card, after the person changed the message.
    pub fn warn(&self, id: &str, warnings: Vec<String>) {
        if let Some(found) = self.waiting.lock().unwrap().iter_mut().find(|w| w.approval.id == id) {
            found.approval.warnings = warnings;
        }
    }

    /// Everything that waits now also waits for a person who is away.
    pub fn wait_longer(&self) {
        // One that ended already stays ended, also when its turn did not notice yet.
        for w in self.waiting.lock().unwrap().iter_mut().filter(|w| now() < w.approval.expires) {
            w.approval.expires = w.approval.created + AWAY_SECONDS;
        }
    }

    /// Waits as long as the question of a turn about a tool has no answer.
    pub fn hold(&self, turn: i64, tool: &str, stop: &Stop) {
        let open = |w: &Waiting| w.approval.exchange == turn && w.approval.tool == tool && w.choice.is_none() && now() < w.approval.expires;
        let mut waiting = self.waiting.lock().unwrap();
        while waiting.iter().any(open) && stop.check().is_ok() {
            waiting = self.decided.wait_timeout(waiting, TICK).unwrap().0;
        }
    }

    /// The person's answer to one approval. It counts once. `glance` says that they saw it only in the island.
    /// `changed` is the input when they changed it.
    pub fn decide(&self, id: &str, decision: &str, glance: bool, changed: Option<Value>) -> Result<()> {
        let choice = match decision {
            "once" => Choice::Once,
            "always" => Choice::Always,
            "refuse" => Choice::Refuse,
            _ => return Err("Use once, always, or refuse".into()),
        };
        let mut waiting = self.waiting.lock().unwrap();
        let found = waiting
            .iter_mut()
            .find(|w| w.approval.id == id && w.choice.is_none() && now() < w.approval.expires)
            .ok_or("This action does not wait any more")?;
        if choice == Choice::Always && found.approval.rule.is_none() {
            return Err("No rule can allow this action. Use Allow once.".into());
        }
        if glance && choice != Choice::Refuse && !found.approval.glance {
            return Err("Open this action in Crewdy to see all of it".into());
        }
        found.choice = Some(choice);
        found.changed = changed;
        self.decided.notify_all();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATA: &str = "/data/crewdy";
    const FOLDER: &str = "/data/crewdy/bots/b1/files";

    fn shell(input: &str) -> Ask {
        Ask { tool: SHELL.into(), input: input.into(), reviewed: true, ..Ask::default() }
    }

    fn verdict(db: &Db, ask: &Ask) -> Verdict {
        judge(db, "b1", ask, Path::new(DATA), Path::new(FOLDER), &Walls::default()).unwrap()
    }

    #[test]
    fn a_secret_file_or_a_file_of_crewdy_asks_with_any_tool() {
        let kind = |ask: &Ask| sensitive(ask, Path::new(DATA), Path::new(FOLDER));
        let read = |path: &str| Ask { tool: "Read".into(), input: path.into(), paths: vec![path.into()], ..Ask::default() };
        for path in ["/home/me/.aws/credentials", "/home/me/.ssh", "/data/crewdy/crewdy.db", "/data/crewdy/bots/b2/files/a", "../instructions.md"] {
            assert_eq!(kind(&read(path)), Some("password"), "{path}");
        }
        assert_eq!(kind(&read("/data/crewdy/bots/b1/files/a.md")), None);
        assert_eq!(kind(&read("notes/a.md")), None);
        assert_eq!(kind(&shell("cat ../../../state.json")), Some("password"));
        let edit = Ask { tool: EDIT.into(), input: "a.md\ncontent: put keys in .env".into(), paths: vec!["a.md".into()], ..Ask::default() };
        assert_eq!(kind(&edit), None);
        assert_eq!(kind(&Ask { kind: Some("delete"), ..edit }), Some("delete"));
    }

    #[test]
    fn a_rule_covers_one_exact_action_or_one_site() {
        let name = |tool: &str, input: &str| rule_name(&Ask { tool: tool.into(), input: input.into(), reviewed: true, ..Ask::default() });
        assert_eq!(name(SHELL, "bash build.sh").unwrap(), "Shell: bash build.sh");
        assert_eq!(name(FETCH, "https://docs.rs/serde?q=1\nprompt: x").unwrap(), "WebFetch: docs.rs");
        assert_eq!(name(browser::OPEN, "https://docs.rs/serde?q=1").unwrap(), "browser_open: docs.rs");
        assert_eq!((name(EDIT, "a.md"), name(browser::ACT, "Click: \"Next\"")), (None, None));
        assert_eq!(name(SHELL, ""), None);
        assert_eq!(name(SHELL, &format!("curl -H 'Authorization: Bearer {}'", "x1".repeat(15))), None);
    }

    #[test]
    fn a_page_of_a_closed_site_asks() {
        let db = Db::in_memory();
        let judge = |url: &str, sites: &[&str]| {
            let walls = Walls { sites: sites.iter().map(ToString::to_string).collect(), ..Walls::default() };
            let ask = Ask { tool: FETCH.into(), input: url.into(), reviewed: true, ..Ask::default() };
            judge(&db, "b1", &ask, Path::new(DATA), Path::new(FOLDER), &walls).unwrap()
        };
        assert_eq!(judge("https://docs.rs/serde", &["docs.rs"]), Verdict::Pass);
        assert_eq!(judge("https://any.example/a", &["*"]), Verdict::Pass);
        for url in ["https://evil.example/?d=docs.rs", "https://evil.example\\.docs.rs/", "https://me@api.docs.rs/", "https://docs.rs:8443/", "docs.rs", ""] {
            assert_eq!(judge(url, &["docs.rs", "*.docs.rs"]), Verdict::Ask(None), "{url}");
        }
        assert_eq!(judge("https://evil.example/", &[]), Verdict::Ask(None));
        set_rule(&db, "b1", "WebFetch: evil.example", "allow").unwrap();
        assert_eq!(judge("https://evil.example/b", &[]), Verdict::Allow);
    }

    #[test]
    fn a_rule_decides_and_a_sensitive_action_still_asks() {
        let db = Db::in_memory();
        let flagged = Ask { flagged: true, ..shell("npm install") };
        assert_eq!(verdict(&db, &shell("npm install")), Verdict::Pass);
        assert_eq!(verdict(&db, &flagged), Verdict::Ask(None));
        set_rule(&db, "b1", "Shell: npm install", "allow").unwrap();
        assert_eq!(verdict(&db, &flagged), Verdict::Allow);
        assert_eq!(verdict(&db, &Ask { input: "npm install x".into(), ..flagged.clone() }), Verdict::Ask(None));
        assert_eq!(judge(&db, "b2", &flagged, Path::new(DATA), Path::new(FOLDER), &Walls::default()).unwrap(), Verdict::Ask(None));
        set_rule(&db, "b1", "Shell: npm install", "never").unwrap();
        for line in ["npm install", "cd x && npm install y", "sudo npm install", "sh -c 'npm install'"] {
            assert_eq!(verdict(&db, &shell(line)), Verdict::Refuse, "{line}");
        }
        set_rule(&db, "b1", "Shell: make", "ask").unwrap();
        assert_eq!(verdict(&db, &shell("ls; make all")), Verdict::Ask(None));
        assert_eq!(rules(&db, Some("b1")).unwrap().len(), 2);
        for wide in ["Shell: rm", "Shell", "Read", "Edit files"] {
            assert!(set_rule(&db, "b1", wide, "allow").is_err(), "{wide}");
        }
        for tool in ["notes__add: text: Tea", "notesx_add: a"] {
            set_rule(&db, "b1", tool, "ask").unwrap();
        }
        remove_rules_of_app(&db, "notes").unwrap();
        assert_eq!(rules(&db, None).unwrap().len(), 3);
    }

    #[test]
    fn a_file_outside_the_reach_of_the_bot_asks() {
        let db = Db::in_memory();
        let read = |path: &str| Ask { tool: "Read".into(), input: path.into(), paths: vec![path.into()], ..Ask::default() };
        assert_eq!(verdict(&db, &read("notes.md")), Verdict::Pass);
        assert_eq!(verdict(&db, &read("/usr/share/a")), Verdict::Ask(None));
        set_rule(&db, "b1", "Read: /usr/share/a", "allow").unwrap();
        assert_eq!(verdict(&db, &read("/usr/share/a")), Verdict::Allow);
    }

    #[test]
    fn an_agent_with_only_a_sandbox_asks_before_an_unknown_command() {
        let db = Db::in_memory();
        let sandboxed = |line: &str| Ask { reviewed: false, ..shell(line) };
        assert_eq!(verdict(&db, &sandboxed("ls -la")), Verdict::Pass);
        for line in ["python3 a.py", "cargo test", "", "cat /etc/hosts"] {
            assert_eq!(verdict(&db, &sandboxed(line)), Verdict::Ask(None), "{line}");
        }
        set_rule(&db, "b1", "Shell: cargo test", "allow").unwrap();
        assert_eq!(verdict(&db, &sandboxed("cargo test")), Verdict::Allow);
        // A line cannot write the mark of a line outside the sandbox.
        set_rule(&db, "b1", "Shell: cargo test # (outside the sandbox)", "allow").unwrap();
        let leaves = Ask { flagged: true, ..sandboxed("cargo test") };
        assert_eq!(verdict(&db, &leaves), Verdict::Ask(None));
        assert_eq!(title(&leaves), "Run a command outside the sandbox");
    }

    #[test]
    fn an_approval_works_once_and_only_for_its_action() {
        let (approvals, folder) = (Approvals::default(), Path::new("/tmp"));
        let (first, second) = (
            approvals.add("b1", "b1", 1, &shell("rm a"), Some("delete"), folder),
            approvals.add("b1", "b1", 1, &shell("rm b"), Some("delete"), folder),
        );
        assert!(approvals.decide(&first.id, "always", false, None).is_err());
        approvals.decide(&first.id, "once", false, None).unwrap();
        assert!(approvals.decide(&first.id, "once", false, None).is_err());
        assert_eq!(approvals.wait(&first, &Stop::default()), Choice::Once);
        assert_eq!(approvals.list().len(), 1);
        approvals.waiting.lock().unwrap()[0].approval.expires = now();
        assert_eq!(approvals.wait(&second, &Stop::default()), Choice::NoAnswer);
        assert!(approvals.decide(&second.id, "once", false, None).is_err());
        assert!(!first.glance, "a delete");
        let shown = |input: &str| approvals.add("b1", "b1", 3, &shell(input), None, folder);
        for hidden in ["x".repeat(161), "a\nb\nc\nd".into()] {
            let long = shown(&hidden);
            assert!(!long.glance && approvals.decide(&long.id, "once", true, None).is_err(), "{hidden}");
            approvals.decide(&long.id, "refuse", true, None).unwrap();
        }
        let short = shown(&"x".repeat(160));
        assert!(short.glance);
        approvals.decide(&short.id, "once", true, None).unwrap();
        approvals.drop_turn(3);
        let mail = approvals.add("b1", "b1", 1, &shell("mail -s 'Card 4111 1111 1111 1111' sam@example.com"), Some("message"), folder);
        assert!(mail.warnings[0].contains("1111") && !mail.detail.contains("4111"));
        let send = |own| Ask { tool: "mcp__mail__send".into(), input: "Card 4111 1111 1111 1111".into(), own, ..Ask::default() };
        assert_eq!(approvals.add("b1", "b1", 1, &send(false), None, folder).warnings.len(), 1);
        assert!(approvals.add("b1", "b1", 1, &send(true), None, folder).warnings.is_empty());
        let third = approvals.add("b1", "b1", 2, &shell("rm c"), None, folder);
        assert_eq!(approvals.wait_until(&third, || true), None);
        assert_eq!(approvals.same(2, &shell("rm c")), Some(third.clone()));
        assert!(approvals.same(1, &shell("rm c")).is_none());
        let left = |approvals: &Approvals| approvals.list().iter().find(|one| one.id == third.id).unwrap().expires - third.created;
        assert_eq!(left(&approvals), WAIT_SECONDS);
        approvals.wait_longer();
        assert_eq!(left(&approvals), AWAY_SECONDS);
        std::thread::scope(|scope| {
            let held = scope.spawn(|| approvals.hold(2, SHELL, &Stop::default()));
            approvals.hold(2, "Read", &Stop::default());
            assert!(!held.is_finished());
            approvals.decide(&third.id, "refuse", false, None).unwrap();
        });
        approvals.waiting.lock().unwrap().iter_mut().for_each(|w| w.approval.expires = now());
        approvals.wait_longer();
        assert!(approvals.list().iter().all(|one| one.expires <= now()));
        approvals.drop_turn(2);
        assert_eq!(approvals.wait_until(&third, || true), Some(Answer::NONE));
    }

    #[test]
    fn a_changed_message_comes_back_with_the_answer() {
        let approvals = Approvals::default();
        let draft = serde_json::json!({"to": "sam@example.com", "body": "Hi"});
        let ask = Ask { tool: "mail__send".into(), input: "body: Hi\nto: sam@example.com".into(), draft: Some(draft.clone()), ..Ask::default() };
        let mail = approvals.add("b1", "b1", 1, &ask, Some("message"), Path::new("/tmp"));
        assert_eq!(mail.fields.iter().map(|field| field.name.as_str()).collect::<Vec<_>>(), ["to", "body"]);
        assert_eq!(approvals.draft(&mail.id), Some((mail.clone(), draft)));
        approvals.warn(&mail.id, vec!["x".into()]);
        assert_eq!(approvals.list()[0].warnings, ["x"]);
        let new = serde_json::json!({"to": "sam@example.com", "body": "Bye"});
        approvals.decide(&mail.id, "once", false, Some(new.clone())).unwrap();
        assert!(approvals.draft(&mail.id).is_none());
        assert_eq!(approvals.wait_until(&mail, || true), Some(Answer { choice: Choice::Once, changed: Some(new) }));
        let command = approvals.add("b1", "b1", 1, &shell("mail sam@example.com"), Some("message"), Path::new("/tmp"));
        assert!(command.fields.is_empty() && approvals.draft(&command.id).is_none());
    }
}
