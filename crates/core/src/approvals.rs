//! Decides which actions need the person, and holds the ones that wait. A money, password, delete, or message action
//! always asks, and no rule can change that. An approval is for one action with its exact input. It works once and
//! expires.

use crate::Result;
use crate::db::Db;
use crate::harness::Stop;
use crate::redact::redact;
use crate::state::now;
use crewdy_protocol::{Approval, Rule};
use rusqlite::{OptionalExtension, params};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// How long an approval waits for the person.
const WAIT_SECONDS: u64 = 30 * 60;
const TICK: Duration = Duration::from_millis(100);
pub const LEVELS: [&str; 3] = ["allow", "ask", "never"];

pub const SHELL: &str = "Shell";
pub const EDIT: &str = "Edit files";
/// Tools that only read. A read of a secret file still asks.
const READ_TOOLS: [&str; 7] = ["Read", "Glob", "Grep", "WebSearch", "Web search", "List files", "Search"];

/// One action that an agent wants to take.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ask {
    /// The agent's ID of the tool call.
    pub call: String,
    /// The tool, such as "Shell".
    pub tool: String,
    /// The exact input: the command, the file, or the address.
    pub input: String,
    /// The agent's own review, or its sandbox, sent this action to the person.
    pub flagged: bool,
    /// The agent says that this action deletes something.
    pub deletes: bool,
    /// The tool belongs to Crewdy, and the gateway checks each call itself.
    pub own: bool,
}

/// What Crewdy does with an action before it asks anyone.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Allow(&'static str),
    /// The agent's own review or sandbox decides.
    Pass,
    Ask(Option<&'static str>),
    Refuse,
}

/// The programs that a shell line starts, with the words after each one.
fn commands(line: &str) -> Vec<Vec<String>> {
    line.split(['\n', ';', '|', '&', '(', ')', '`', '{', '}'])
        .map(|part| {
            part.split_whitespace()
                .map(|word| word.trim_matches(['"', '\'', '$']).to_string())
                // Skip words that run the next word, and settings such as `A=b`.
                .skip_while(|word| {
                    word.is_empty()
                        || (word.contains('=') && !word.starts_with('-'))
                        || ["sudo", "env", "command", "exec", "nohup", "time", "xargs", "then", "do", "else", "if", "!", "builtin"]
                            .contains(&word.as_str())
                })
                .collect::<Vec<_>>()
        })
        .filter(|words| !words.is_empty())
        .collect()
}

fn program(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

const SECRET_PATHS: [&str; 12] = [
    "/.ssh/", "/.aws/", "/.gnupg/", "/.config/gcloud", "/.azure/", ".env", "id_rsa", "id_ed25519", "credentials",
    "/keychains", ".pem", "auth.json",
];

fn is_secret_path(text: &str) -> bool {
    let text = text.to_lowercase();
    text.split([' ', '"', '\'', '\n', '=', ':']).any(|word| {
        SECRET_PATHS.iter().any(|path| match *path {
            // `.env` and `.env.local` hold secrets. `.environment` and `x.envelope` do not.
            ".env" => word.rsplit('/').next().is_some_and(|file| file == ".env" || file.starts_with(".env.")),
            _ => word.contains(path) || word.starts_with(path.trim_start_matches('/')) && path.starts_with('/'),
        })
    })
}

/// The kind of sensitive action in a shell line. It knows common commands only, so the agent's review and its sandbox
/// stay in place behind it.
fn shell_kind(line: &str) -> Option<&'static str> {
    let has = |words: &[String], wanted: &[&str]| words.iter().any(|word| wanted.contains(&word.as_str()));
    for words in commands(line) {
        let (first, rest) = (program(&words[0]).to_lowercase(), &words[1..]);
        match first.as_str() {
            "rm" | "rmdir" | "unlink" | "shred" | "srm" | "trash" | "mkfs" | "dd" | "truncate" | "diskutil" => return Some("delete"),
            "find" if has(rest, &["-delete", "rm", "/bin/rm"]) => return Some("delete"),
            "git" if has(rest, &["clean", "filter-branch"])
                || (has(rest, &["reset"]) && has(rest, &["--hard"]))
                || (has(rest, &["push"]) && has(rest, &["--force", "-f", "--force-with-lease", "--delete"]))
                || (has(rest, &["branch", "tag"]) && has(rest, &["-d", "-D", "--delete"])) => return Some("delete"),
            "gh" if has(rest, &["delete"]) => return Some("delete"),
            "gh" if has(rest, &["create", "comment", "review", "merge", "close"]) => return Some("message"),
            "mail" | "mailx" | "sendmail" | "mutt" | "msmtp" | "swaks" | "imessage" | "slack" => return Some("message"),
            "osascript" => return Some("message"),
            "stripe" => return Some("money"),
            "security" | "secret-tool" | "op" | "pass" | "printenv" | "ssh-add" | "gpg" => return Some("password"),
            // A shell inside the shell hides its command in the words after it.
            "sh" | "bash" | "zsh" | "eval" | "python" | "python3" | "node" | "perl" | "ruby" => {
                let inner = rest.join(" ").to_lowercase();
                if ["rm -", "rmtree", "unlink(", "os.remove", "rmsync"].iter().any(|word| inner.contains(word)) {
                    return Some("delete");
                }
            }
            _ => {}
        }
    }
    let lower = line.to_lowercase();
    if lower.contains("drop table") || lower.contains("drop database") || lower.contains("delete from") {
        return Some("delete");
    }
    is_secret_path(line).then_some("password")
}

/// "delete", "message", "money", "password", or none for a routine action.
pub fn sensitive(ask: &Ask) -> Option<&'static str> {
    if ask.deletes {
        return Some("delete");
    }
    match ask.tool.as_str() {
        SHELL => shell_kind(&ask.input),
        // A web search for ".env" reads no file.
        "WebSearch" | "Web search" => None,
        _ => is_secret_path(&ask.input).then_some("password"),
    }
}

/// The name that a rule uses. A shell rule covers one program and its subcommand, or one exact line when the line runs
/// more than one program. So "always allow" for `git status` never covers `git push`, or `curl`.
pub fn rule_name(tool: &str, input: &str) -> String {
    if tool != SHELL {
        return tool.into();
    }
    let runs = commands(input);
    let plain = !input.contains(['`', '$', '>', '<', '\n', ';', '&', '|', '(']);
    match runs.as_slice() {
        [words] if plain => {
            let sub = words.get(1).filter(|word| word.chars().all(|c| c.is_ascii_alphabetic() || c == '-') && !word.starts_with('-'));
            let shown = std::iter::once(program(&words[0])).chain(sub.map(String::as_str)).collect::<Vec<_>>().join(" ");
            format!("{SHELL}: {shown}")
        }
        _ => format!("{SHELL}: {}", redact(input.trim())),
    }
}

/// One plain line for the card.
pub fn title(ask: &Ask) -> String {
    match ask.tool.as_str() {
        SHELL => "Run a command".into(),
        EDIT | "Edit" | "Write" => "Change files".into(),
        "WebFetch" => "Open a web page".into(),
        "Read" => "Read a file".into(),
        tool => format!("Use {tool}"),
    }
}

pub fn judge(db: &Db, bot: &str, ask: &Ask) -> Result<Verdict> {
    if ask.own {
        return Ok(Verdict::Allow("Crewdy"));
    }
    let level = rule_level(db, bot, &rule_name(&ask.tool, &ask.input))?;
    if level.as_deref() == Some("never") {
        return Ok(Verdict::Refuse);
    }
    if let Some(kind) = sensitive(ask) {
        return Ok(Verdict::Ask(Some(kind)));
    }
    Ok(match level.as_deref() {
        Some("allow") => Verdict::Allow("rule"),
        Some(_) => Verdict::Ask(None),
        None if READ_TOOLS.contains(&ask.tool.as_str()) => Verdict::Allow("read tool"),
        None if ask.flagged => Verdict::Ask(None),
        None => Verdict::Pass,
    })
}

fn rule_level(db: &Db, bot: &str, tool: &str) -> Result<Option<String>> {
    Ok(db
        .conn()
        .query_row("SELECT level FROM rules WHERE bot = ? AND tool = ?", [bot, tool], |row| row.get(0))
        .optional()?)
}

pub fn set_rule(db: &Db, bot: &str, tool: &str, level: &str) -> Result<()> {
    if !LEVELS.contains(&level) {
        return Err("Use allow, ask, or never".into());
    }
    let tool = tool.trim();
    let line = tool.strip_prefix(&format!("{SHELL}: ")).unwrap_or(tool);
    if level == "allow" && shell_kind(line).is_some() {
        return Err("This action always asks. A rule cannot allow it.".into());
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

struct Waiting {
    approval: Approval,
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
    pub fn add(&self, chat: &str, bot: &str, turn: i64, ask: &Ask, kind: Option<&str>) -> Approval {
        let approval = Approval {
            id: format!("a{}", self.count.fetch_add(1, Ordering::Relaxed)),
            chat: chat.into(),
            bot: bot.into(),
            exchange: turn,
            tool: ask.tool.clone(),
            title: title(ask),
            detail: redact(&ask.input),
            sensitive: kind.map(Into::into),
            created: now(),
            expires: now() + WAIT_SECONDS,
        };
        self.waiting.lock().unwrap().push(Waiting { approval: approval.clone(), choice: None });
        approval
    }

    /// Waits for the person. A stop or the time limit ends the wait with no answer.
    pub fn wait(&self, approval: &Approval, stop: &Stop) -> Choice {
        let mut waiting = self.waiting.lock().unwrap();
        loop {
            let Some(at) = waiting.iter().position(|w| w.approval.id == approval.id) else {
                return Choice::NoAnswer;
            };
            let ended = stop.is_stopped() || now() >= approval.expires;
            if let Some(choice) = waiting[at].choice.or(ended.then_some(Choice::NoAnswer)) {
                waiting.remove(at);
                return choice;
            }
            waiting = self.decided.wait_timeout(waiting, TICK).unwrap().0;
        }
    }

    /// The person's answer to one approval. It counts once.
    pub fn decide(&self, id: &str, decision: &str) -> Result<()> {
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
        if choice == Choice::Always && found.approval.sensitive.is_some() {
            return Err("This action always asks. Use Allow once.".into());
        }
        found.choice = Some(choice);
        self.decided.notify_all();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(input: &str) -> Ask {
        Ask { tool: SHELL.into(), input: input.into(), ..Ask::default() }
    }

    #[test]
    fn deletes_messages_money_and_passwords_are_sensitive() {
        for (line, kind) in [
            ("rm -rf build", "delete"),
            ("cd x && sudo /bin/rm a", "delete"),
            ("ls | xargs rm", "delete"),
            ("find . -name '*.tmp' -delete", "delete"),
            ("git push --force origin main", "delete"),
            ("bash -c 'rm -r x'", "delete"),
            ("echo $(rm x)", "delete"),
            ("sqlite3 a.db 'DROP TABLE users'", "delete"),
            ("echo hi | mail -s hi sam@example.com", "message"),
            ("gh pr comment 3 -b hi", "message"),
            ("stripe refunds create", "money"),
            ("cat .env", "password"),
            ("cat ~/.ssh/id_ed25519", "password"),
            ("security find-generic-password -w", "password"),
        ] {
            assert_eq!(shell_kind(line), Some(kind), "{line}");
        }
        for line in ["ls -la", "git status", "cargo test", "echo form > a.txt", "cat environment.md", "npm run build"] {
            assert_eq!(shell_kind(line), None, "{line}");
        }
        let read = Ask { tool: "Read".into(), input: "/home/me/.aws/credentials".into(), ..Ask::default() };
        assert_eq!(sensitive(&read), Some("password"));
        let edit = Ask { tool: EDIT.into(), input: "delete a.txt".into(), deletes: true, ..Ask::default() };
        assert_eq!(sensitive(&edit), Some("delete"));
    }

    #[test]
    fn a_shell_rule_covers_one_program_or_one_exact_line() {
        assert_eq!(rule_name(SHELL, "git status -s"), "Shell: git status");
        assert_eq!(rule_name(SHELL, "/usr/bin/curl https://x.example"), "Shell: curl");
        assert_eq!(rule_name(SHELL, "ls && curl x"), "Shell: ls && curl x");
        assert_eq!(rule_name(SHELL, "echo $(curl x)"), "Shell: echo $(curl x)");
        assert_eq!(rule_name("WebFetch", "https://x.example"), "WebFetch");
    }

    #[test]
    fn a_rule_decides_and_a_sensitive_action_still_asks() {
        let db = Db::in_memory();
        let flagged = Ask { flagged: true, ..shell("npm install") };
        assert_eq!(judge(&db, "b1", &shell("npm install")).unwrap(), Verdict::Pass);
        assert_eq!(judge(&db, "b1", &flagged).unwrap(), Verdict::Ask(None));
        set_rule(&db, "b1", "Shell: npm install", "allow").unwrap();
        assert_eq!(judge(&db, "b1", &flagged).unwrap(), Verdict::Allow("rule"));
        assert_eq!(judge(&db, "b2", &flagged).unwrap(), Verdict::Ask(None));
        set_rule(&db, "b1", "Shell: npm install", "never").unwrap();
        assert_eq!(judge(&db, "b1", &flagged).unwrap(), Verdict::Refuse);
        assert_eq!(rules(&db, Some("b1")).unwrap().len(), 1);
        assert!(set_rule(&db, "b1", "Shell: rm", "allow").is_err());
        set_rule(&db, "b1", "Read", "allow").unwrap();
        let secret = Ask { tool: "Read".into(), input: "/x/.env".into(), ..Ask::default() };
        assert_eq!(judge(&db, "b1", &secret).unwrap(), Verdict::Ask(Some("password")));
    }

    #[test]
    fn an_approval_works_once_and_only_for_its_action() {
        let approvals = Approvals::default();
        let (first, second) = (
            approvals.add("b1", "b1", 1, &shell("rm a"), Some("delete")),
            approvals.add("b1", "b1", 1, &shell("rm b"), Some("delete")),
        );
        assert!(approvals.decide(&first.id, "always").is_err());
        approvals.decide(&first.id, "once").unwrap();
        assert!(approvals.decide(&first.id, "once").is_err());
        assert_eq!(approvals.wait(&first, &Stop::default()), Choice::Once);
        assert_eq!(approvals.list().len(), 1);
        assert_eq!(approvals.wait(&Approval { expires: now(), ..second.clone() }, &Stop::default()), Choice::NoAnswer);
        assert!(approvals.decide(&second.id, "once").is_err());
    }
}
