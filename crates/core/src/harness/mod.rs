//! A harness is the agent that does a bot's work: Claude Code, Codex, or Antigravity. Crewdy starts the command line
//! program that the person installed and signed in to, so the work runs on the person's own plan. Crewdy holds no
//! provider key and reads no sign-in token. It owns the bot: its name, instructions, chat, and approvals.
//!
//! Each turn starts one agent process and resumes the bot's saved session, so an idle bot uses no memory.

mod antigravity;
mod claude;
mod codex;
mod process;
mod stub;

pub use stub::testing;
pub use process::{Agent, Stop, end, find as find_program, plain_command, signal};

use crate::approvals::Ask;
use crate::gateway::Access;
use crate::history::cut;
use crate::redact::redact;
use crate::sandbox::Walls;
use crewdy_protocol::{Harness as HarnessInfo, Model, Tokens, Usage};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The harness of a bot from an older state file, which had no agent.
pub const DEFAULT: &str = stub::Stub::ID;

pub const READY: &str = "ready";
pub const MISSING: &str = "missing";
pub const SIGNED_OUT: &str = "signed_out";
pub const UNKNOWN: &str = "unknown";
const PROBLEM_LIMIT: usize = 300;

/// A file that goes to the agent with the prompt.
pub struct Attachment {
    pub path: PathBuf,
    /// `files::PICTURE` or `files::PDF`.
    pub kind: &'static str,
    /// The media type, such as "image/png".
    pub media: &'static str,
    /// The bytes in Base64.
    pub data: String,
}

/// What an agent needs for one turn.
pub struct Turn<'a> {
    /// The bot's name.
    pub bot: &'a str,
    /// The folder where the bot works.
    pub folder: &'a Path,
    pub instructions: &'a str,
    pub prompt: &'a str,
    /// The agent's own session to go on with, or none for a new one.
    pub session: Option<&'a str>,
    /// Crewdy's own tools for this turn, or none.
    pub gateway: Option<&'a Access>,
    /// What its commands can reach.
    pub walls: &'a Walls,
    /// The turn only reads what is on this computer. An agent whose own tools do not ask Crewdy turns them off.
    pub only_reads: bool,
    pub files: &'a [Attachment],
    /// The model and the effort that the person chose, or empty for the default of the agent.
    pub model: &'a str,
    pub effort: &'a str,
}

/// What an agent reports while it works.
#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    Session(String),
    Model(String),
    /// More text of the reply.
    Text(String),
    /// The next text is a new message, such as after a tool.
    Break,
    Tool { id: String, name: String, input: String },
    ToolEnd { id: String, output: String, ok: bool },
    Tokens(Tokens),
}

/// The answer to an `Ask`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Decision {
    /// The person or a rule said yes.
    Allow,
    /// Crewdy has no objection. The agent's own review or its sandbox decides.
    Pass,
    Refuse,
}

/// Crewdy's side of a turn. The adapter calls it from the thread that reads the agent.
pub trait Listen {
    fn update(&self, update: Update);
    /// Asks before an action, and waits for the answer.
    fn ask(&self, ask: Ask) -> Decision;
}

/// Why a turn ended with no full answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Halt {
    /// The person stopped it.
    Stopped,
    /// A prompt from the person goes first. The session goes on after it.
    Paused,
    /// The agent does not know the session any more, so the turn needs a new one.
    NoSession,
    /// What went wrong, with the fix when there is one.
    Failed(String),
}

impl Halt {
    pub fn reason(self) -> String {
        match self {
            Self::Failed(reason) => reason,
            _ => "Stopped".into(),
        }
    }
}

impl<E: std::fmt::Display> From<E> for Halt {
    fn from(error: E) -> Self {
        Self::Failed(error.to_string())
    }
}

pub trait Harness: Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    /// What decides about an action that Crewdy passes on: "agent review" or "sandbox".
    fn guard(&self) -> &'static str {
        "agent review"
    }
    /// True when Crewdy sets the limits of the agent's sandbox, so it can close every place to write.
    fn has_walls(&self) -> bool {
        true
    }
    /// True when the agent calls a tool of the gateway with no word to Crewdy first, and can wait for hours in the call.
    fn waits_in_gateway(&self) -> bool {
        false
    }
    /// Whether the agent is installed and signed in. It starts the agent's own status command, so it is slow.
    fn check(&self) -> HarnessInfo;
    /// Whether the agent takes a PDF with the prompt. Another agent gets the text of the PDF in a file.
    fn reads_pdfs(&self) -> bool {
        false
    }
    /// The models as the agent itself lists them. It starts the agent, so it is slow, and it uses nothing of the plan.
    fn models(&self) -> Result<Vec<Model>, Halt> {
        Ok(Vec::new())
    }
    /// The plan and its limits, as the provider reports them. None when the agent reports nothing.
    fn usage(&self) -> Result<Option<Usage>, Halt> {
        Ok(None)
    }
    /// Runs one turn to its end. It returns soon after `stop` is set.
    fn run(&self, turn: &Turn, listen: &dyn Listen, stop: &Stop) -> Result<(), Halt>;
}

const ALL: &[&dyn Harness] = &[&claude::Claude, &codex::Codex, &antigravity::Antigravity, &stub::Stub];

/// Removes what an agent left behind after a crash. Call this before the first turn.
pub fn clean_up() {
    claude::remove_old_configs();
}

pub fn find(id: &str) -> Option<&'static dyn Harness> {
    ALL.iter().copied().find(|harness| harness.id() == id)
}

/// The letters in the name of a model.
const NAME_LIMIT: usize = 100;

/// The agents that a person can pick. The test agent is only for tests.
fn offered() -> impl Iterator<Item = &'static dyn Harness> {
    ALL.iter().copied().filter(|harness| harness.id() != DEFAULT || stub::testing())
}

/// The agents before the first check.
pub fn unchecked() -> Vec<HarnessInfo> {
    offered().map(|harness| info(harness, UNKNOWN, "", "")).collect()
}

/// True for a text that can be the name of a model or an effort. Both go in a command line, where a text that starts with a
/// hyphen is an option of the program.
pub fn is_name(text: &str) -> bool {
    text.len() <= NAME_LIMIT && !text.starts_with('-') && text.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:/@[]".contains(c))
}

/// Stops a turn whose model or effort the agent does not offer any more. An agent can take another one with no word.
/// With no list there is nothing to check, and the agent decides.
fn check_choice(harness: &dyn Harness, models: &[Model], turn: &Turn) -> Result<(), Halt> {
    let found = models.iter().find(|model| if turn.model.is_empty() { model.is_default } else { model.id == turn.model });
    let gone = |what: String| Err(Halt::Failed(format!("{what} now. Choose another one in Details.")));
    match found {
        None if !turn.model.is_empty() && !models.is_empty() => gone(format!("{} does not offer the model {}", harness.name(), turn.model)),
        Some(model) if !turn.effort.is_empty() && !model.efforts.iter().any(|effort| effort == turn.effort) => {
            gone(format!("{} does not take the effort {}", model.name, turn.effort))
        }
        _ => Ok(()),
    }
}

/// Checks each agent, all at the same time.
pub fn check_all() -> Vec<HarnessInfo> {
    std::thread::scope(|scope| {
        let checks: Vec<_> = offered().map(|harness| scope.spawn(move || harness.check())).collect();
        checks.into_iter().filter_map(|check| check.join().ok()).collect()
    })
}

/// The Unix time of a time in UTC, such as "2027-01-06T07:59:24Z". 0 for any other text.
fn unix(time: &str) -> u64 {
    let numbers: Vec<i64> = time.split(|c: char| !c.is_ascii_digit()).take(6).filter_map(|part| part.parse().ok()).collect();
    let [year, month, day, hour, minute, second] = numbers[..] else {
        return 0;
    };
    // Days since 1970, with years that start in March, so a leap day is the last day of its year.
    let (year, month) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = year * 365 + year / 4 - year / 100 + year / 400 + (month * 153 + 2) / 5 + day - 719_469;
    u64::try_from(((days * 24 + hour) * 60 + minute) * 60 + second).unwrap_or(0)
}

fn info(harness: &dyn Harness, status: &str, fix: &str, version: &str) -> HarnessInfo {
    HarnessInfo {
        id: harness.id().into(),
        name: harness.name().into(),
        status: status.into(),
        fix: fix.into(),
        version: version.into(),
        problem: String::new(),
    }
}

/// An agent that is signed out, with its own words about it.
fn signed_out(harness: &dyn Harness, fix: &str, version: &str, words: &str) -> HarnessInfo {
    let line = words.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    HarnessInfo { problem: cut(&redact(line), PROBLEM_LIMIT), ..info(harness, SIGNED_OUT, fix, version) }
}

/// The fields that hold a command. The other fields of a command, such as its time limit, change nothing for the person.
const COMMAND_FIELDS: [&str; 3] = ["command", "CommandLine", "cmd"];
/// The other fields that say what a tool does, best first. Each agent has its own names.
const MAIN_FIELDS: [&str; 6] = ["url", "file_path", "path", "Path", "AbsolutePath", "query"];

/// The input of a tool as a person reads it: the command, the file, or the address. Other input shows as JSON.
pub(crate) fn detail(input: &Value) -> String {
    let Some(fields) = input.as_object() else {
        return input.as_str().map_or_else(|| if input.is_null() { String::new() } else { input.to_string() }, Into::into);
    };
    if let Some(command) = COMMAND_FIELDS.iter().find_map(|name| fields.get(*name)?.as_str()) {
        return command.into();
    }
    let Some((name, main)) = MAIN_FIELDS.iter().find_map(|name| Some((*name, fields.get(*name)?.as_str()?))) else {
        return if fields.is_empty() { String::new() } else { serde_json::to_string_pretty(input).unwrap_or_default() };
    };
    // A file change shows its text too, because the person approves exactly this.
    let rest = fields.iter().filter(|(field, _)| *field != name).map(|(field, value)| {
        format!("{field}: {}", value.as_str().map_or_else(|| value.to_string(), Into::into))
    });
    std::iter::once(main.to_string()).chain(rest).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Keeps what an adapter reports, and gives each question the same answer.
    pub struct Log {
        answer: Decision,
        updates: RefCell<Vec<Update>>,
        asks: RefCell<Vec<Ask>>,
    }

    impl Log {
        pub fn new(answer: Decision) -> Self {
            Self { answer, updates: RefCell::default(), asks: RefCell::default() }
        }

        pub fn updates(&self) -> Vec<Update> {
            self.updates.borrow().clone()
        }

        pub fn asks(&self) -> Vec<Ask> {
            self.asks.borrow().clone()
        }
    }

    impl Listen for Log {
        fn update(&self, update: Update) {
            self.updates.borrow_mut().push(update);
        }

        fn ask(&self, ask: Ask) -> Decision {
            self.asks.borrow_mut().push(ask);
            self.answer
        }
    }

    #[test]
    fn a_tool_input_reads_as_its_main_part() {
        let input = serde_json::json!({"command": "ls", "timeout": 5});
        assert_eq!(detail(&input), "ls");
        assert_eq!(detail(&serde_json::json!({"file_path": "/a", "content": "hi"})), "/a\ncontent: hi");
        assert_eq!(detail(&serde_json::json!({"to": "sam"})), "{\n  \"to\": \"sam\"\n}");
        assert_eq!(detail(&Value::Null), "");
    }

    pub fn turn<'a>(prompt: &'a str, model: &'a str, effort: &'a str, walls: &'a Walls) -> Turn<'a> {
        Turn { bot: "Nova", folder: Path::new("/tmp"), instructions: "", prompt, session: None, gateway: None, walls, files: &[], model, effort, only_reads: false }
    }

    #[test]
    fn a_choice_that_the_agent_does_not_offer_stops_the_turn() {
        let (walls, agent) = (Walls::default(), find("claude").unwrap());
        let model = |id: &str, efforts: &[&str], is_default| Model {
            id: id.into(),
            name: id.to_uppercase(),
            efforts: efforts.iter().map(|effort| effort.to_string()).collect(),
            is_default,
            ..Model::default()
        };
        let models = [model("", &["low"], true), model("big", &["low", "max"], false), model("small", &[], false)];
        let check = |id: &str, effort: &str| check_choice(agent, &models, &turn("", id, effort, &walls)).map_err(Halt::reason);
        for (id, effort) in [("", ""), ("", "low"), ("big", "max"), ("small", "")] {
            assert_eq!(check(id, effort), Ok(()), "{id} {effort}");
        }
        assert_eq!(check("old", "").unwrap_err(), "Claude Code does not offer the model old now. Choose another one in Details.");
        assert_eq!(check("small", "low").unwrap_err(), "SMALL does not take the effort low now. Choose another one in Details.");
        assert!(check("", "max").is_err());
        assert!(check_choice(agent, &[], &turn("", "old", "max", &walls)).is_ok());
    }

    #[test]
    fn a_time_reads_as_seconds() {
        assert_eq!((unix("1970-01-01T00:00:00Z"), unix("2027-01-06T07:59:24Z")), (0, 1_799_222_364));
        assert_eq!((unix("2028-02-29T00:00:00.123+00:00"), unix("2028-03-01T00:00:00Z")), (1_835_395_200, 1_835_481_600));
        assert_eq!(unix("soon"), 0);
    }

    #[test]
    fn the_known_agents_are_found_by_id() {
        for id in ["claude", "codex", "antigravity", DEFAULT] {
            assert_eq!(find(id).unwrap().id(), id);
        }
        assert!(find("nope").is_none());
        assert!(unchecked().iter().all(|harness| harness.status == UNKNOWN));
    }
}
