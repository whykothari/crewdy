//! The messages between the Crewdy backend and its frontends.
//!
//! This crate has serde types only, with no logic and no I/O. The backend and every frontend agree on these
//! shapes, so a change here is a change to the contract. JSON field names are the Rust field names.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The backend sends this event after any change. The frontend then asks for a new `View`.
pub const CHANGED: &str = "changed";
/// The backend sends this event with the number of the take while it records a wake name or the sentence.
pub const TRAINING: &str = "training";
/// The backend sends this event with a menu command ID, such as "back".
pub const MENU: &str = "menu";

/// The backend sends this event with an `Island` when the mouse comes to the notch or leaves it, and when the screen changes.
pub const ISLAND: &str = "island";

/// The number of status lines in `View::lines`.
pub const LINES: usize = 4;

/// The backend sends this event with a `Stream` while a bot writes its reply.
pub const STREAM: &str = "stream";
/// The backend sends this event with a `Notice` when a bot needs the person or speaks first.
pub const NOTICE: &str = "notice";

/// One prompt and its answer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Exchange {
    pub id: i64,
    /// The bot that answers.
    pub bot: String,
    pub time: u64,
    pub prompt: String,
    pub answer: String,
    pub choices: Vec<String>,
    /// When the answer came. The chat shows how long the bot took.
    pub answered: u64,
    /// "queued", "working", "waiting" (for an approval), "paused", "done", "failed", "interrupted", or "note".
    /// A note is a line from Crewdy, such as "Switched to Codex", and its text is in `answer`.
    pub status: String,
    /// Why the turn failed, or what stopped it.
    pub error: String,
    /// Who sent the prompt: "user", "routine:<id>", "bot:<id>" for a bot that asked, or "interview" and "hello" when a bot
    /// speaks first, and "idea" for work that the bot suggested and the person started.
    pub origin: String,
    /// The name of the harness that answered.
    pub harness: String,
    pub model: String,
    /// The tokens that the agent reports for this turn, or none.
    pub tokens: Option<Tokens>,
    pub calls: Vec<ToolCall>,
    /// The files that the person attached to the prompt.
    pub attached: Vec<BotFile>,
    /// The files that the bot made or changed in this turn, the newest first.
    pub made: Vec<BotFile>,
}

/// A file in the work folder of a bot.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BotFile {
    /// The place in the work folder, such as "site/index.html".
    pub path: String,
    pub name: String,
    /// "picture", "pdf", "text", or "other", from the bytes of the file.
    pub kind: String,
    pub size: u64,
    /// When the file changed last.
    pub time: u64,
}

/// What the preview of a file shows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileView {
    pub file: BotFile,
    /// A picture as a data URL, or empty.
    pub data: String,
    /// The start of a text file, or empty.
    pub text: String,
    /// The text has more than the preview shows.
    pub cut: bool,
}

/// A file that waits for its prompt. `send_prompt` takes the IDs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
}

/// One tool that a bot used in a turn. The chat shows it as a card, closed by default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: String,
    pub output: String,
    /// "running", "done", "failed", or "refused".
    pub status: String,
    /// Who approved or refused it: "you", "rule", "sandbox", "agent review", "read tool", or "no answer".
    pub who: String,
}

/// The text of a reply so far.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stream {
    pub chat: String,
    pub id: i64,
    pub text: String,
}

/// One message that a search found.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hit {
    pub id: i64,
    pub chat: String,
    pub bot: String,
    pub time: u64,
    /// The words around the text that the person searched for.
    pub line: String,
}

/// A line for the person. The window shows it as a toast, and as a system notification when it is not in front.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notice {
    pub chat: String,
    pub title: String,
    pub text: String,
    /// "info", "notice", or "urgent".
    pub level: String,
}

/// A harness that a bot can run on, such as Claude Code.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Harness {
    pub id: String,
    pub name: String,
    /// "ready", "missing", "signed_out", or "unknown" while the first check runs.
    pub status: String,
    /// What to do when the status is not ready.
    pub fix: String,
    pub version: String,
    /// What the agent itself said when it is not ready.
    pub problem: String,
}

/// A model that an agent offers, as the agent itself lists it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub about: String,
    /// The levels of thinking that the model takes, the lowest first. Empty when it has none.
    pub efforts: Vec<String>,
    /// The effort with no choice, or empty when the agent does not say.
    pub effort: String,
    /// The model with no choice.
    pub is_default: bool,
}

/// One limit of a plan, as the provider reports it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    /// Such as "5 hours" or "Week".
    pub name: String,
    /// The part of the limit that is used, from 0 to 100.
    pub used: f64,
    /// When the limit starts again, or 0 when the provider does not say.
    pub resets: u64,
}

/// The plan of one agent. Every number comes from the provider.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub id: String,
    pub name: String,
    pub plan: String,
    /// Empty when the agent reports nothing.
    pub limits: Vec<Limit>,
    /// Why the last check failed, or empty.
    pub problem: String,
    pub checked: u64,
}

/// One thing that Crewdy needs, from a real check.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub id: String,
    pub name: String,
    /// "ready", "needs" (the person must do something), "optional" (Crewdy works without it), or "unchecked" (the sandbox
    /// test did not run it).
    pub status: String,
    pub detail: String,
    pub fix: String,
}

/// A folder of the person that a bot can use.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Folder {
    pub path: String,
    /// False lets the bot only read.
    pub write: bool,
}

/// What the commands of a bot can reach.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sandbox {
    /// "strict", "standard", or "open".
    pub preset: String,
    /// The sites that commands can reach in the standard preset, such as "docs.rs" or "*.github.com".
    pub sites: Vec<String>,
    pub folders: Vec<Folder>,
}

impl Default for Sandbox {
    fn default() -> Self {
        let sites = [
            "github.com", "*.github.com", "*.githubusercontent.com", "registry.npmjs.org", "pypi.org", "files.pythonhosted.org",
            "crates.io", "*.crates.io",
        ];
        Self { preset: "strict".into(), sites: sites.map(String::from).into(), folders: Vec::new() }
    }
}

/// A bot that the person can bring from another app. Crewdy shows it first, and the person picks what comes in.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportBot {
    pub name: String,
    pub role: String,
    pub instructions: String,
    pub memories: Vec<String>,
    /// Imported routines start off.
    pub routines: Vec<ImportRoutine>,
    /// Apps that the bot used. The person connects each one again.
    pub apps: Vec<String>,
    /// What Crewdy changed or left out, in plain sentences.
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportRoutine {
    pub name: String,
    pub instruction: String,
    /// A cron line with 5 fields.
    pub schedule: String,
    /// Crewdy could not read the time in the export, so the schedule is once a day.
    pub guessed: bool,
}

/// A message with the exact texts that go in the file of a shared chat.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SharedTurn {
    pub id: i64,
    /// Who wrote the prompt.
    pub author: String,
    pub prompt: String,
    /// The name of the bot.
    pub bot: String,
    /// The tool steps, each as one text. They go in the file only when the person says so.
    pub calls: Vec<String>,
    pub answer: String,
}

/// What `share_preview` gives. It takes `hide`, as `share_chat` does, and with no `hide` it takes out each detail.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SharePreview {
    /// The name of the chat, as it goes in the file.
    pub name: String,
    pub turns: Vec<SharedTurn>,
    /// What names a person in the chat. `share_chat` hides the ones that the person picks.
    pub details: Vec<ShareDetail>,
}

/// A text in a chat that names a person.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ShareDetail {
    /// "folder" (the home folder), "email", "phone", or "name" (the user name on this computer).
    pub kind: String,
    /// The exact text. `hide` of `share_chat` takes it.
    pub text: String,
    /// What stands in its place in the file, such as "[email]".
    pub mark: String,
    /// The messages that have it, without their tool steps.
    pub turns: Vec<i64>,
    /// The messages that have it in a tool step.
    pub tools: Vec<i64>,
}

/// A bug report. The person sees exactly this text before it goes anywhere.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub title: String,
    pub body: String,
}

/// A question beside the main chat of a bot or a group. Its turns are in `history_page`, by its ID.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SideChat {
    /// The ID of the main chat, "~side~", and a part of its own.
    pub id: String,
    /// The start of the first question.
    pub title: String,
    pub time: u64,
    pub turns: i64,
}

/// One text of a message that a bot wants to send through an app. The person can change it on the approval card.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Field {
    /// The name of the field in the input of the tool.
    pub name: String,
    /// The text, or a list of texts with commas between them.
    pub value: String,
    /// The value is no text, such as a number, so the person cannot change it.
    pub fixed: bool,
    /// The value has a private detail or a key, which `value` hides. `approval_fields` gives the whole text.
    pub hidden: bool,
}

/// An action that waits for the person.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Approval {
    pub id: String,
    pub chat: String,
    pub bot: String,
    pub exchange: i64,
    pub tool: String,
    /// One plain line, such as "Run a command".
    pub title: String,
    /// The exact input, after secrets are masked.
    pub detail: String,
    /// The fields of an outgoing message that the person can change, or none for each other action.
    pub fields: Vec<Field>,
    /// The person can look at the file that the action makes.
    pub has_file: bool,
    /// "delete", "message", "money", or "password". These need a click each time and cannot get a rule.
    pub sensitive: Option<String>,
    /// The rule that "Always allow" makes. None when no rule can hold this action.
    pub rule: Option<String>,
    /// What the check of an outgoing message found, such as "Card number that ends in 1111".
    pub warnings: Vec<String>,
    /// All of it fits in the small island, and it deletes, sends, and pays nothing. So the person can say yes to it there.
    pub glance: bool,
    pub created: u64,
    pub expires: u64,
}

/// A sign-in that a bot asks for. The person types it in a box of its own, and no bot gets it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Login {
    pub id: String,
    pub chat: String,
    pub bot: String,
    /// The exact site that gets it, such as "https://example.com".
    pub site: String,
    /// The page and its form, as they are when the bot asks: the path, the title, the words of the button, and the other site
    /// that gets the form, or empty.
    pub page: String,
    pub title: String,
    pub button: String,
    pub sends_to: String,
    /// The words of the bot.
    pub reason: String,
    /// What the page asks for now. Some sites ask for the name first and the password on the next page.
    pub user: bool,
    pub password: bool,
    pub code: bool,
    /// Crewdy keeps a sign-in for this site that fits the page.
    pub saved: bool,
    pub expires: u64,
}

/// The browser of a bot, as the window shows it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Computer {
    /// The name of the browser on this computer that bots use, or empty when there is none.
    pub browser: String,
    pub open: bool,
    /// The person has the control, and the bot waits.
    pub control: bool,
    pub url: String,
    pub title: String,
    /// A JPEG in Base64, or empty when the window asks for none.
    pub picture: String,
    /// What the person did so far, while they teach a task.
    pub steps: Option<Vec<String>>,
    /// A routine has no room for more steps.
    pub steps_full: bool,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    pub id: i64,
    pub bot: String,
    pub tool: String,
    /// "allow", "ask", or "never".
    pub level: String,
    pub created: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AuditRow {
    pub id: i64,
    pub time: u64,
    pub bot: String,
    pub tool: String,
    /// "decision" or "result".
    pub kind: String,
    pub input: String,
    pub result: String,
    /// The same names as in `ToolCall::who`.
    pub who: String,
}

/// A chat with more than one bot, or a chat for one piece of work. The main chat of a bot has the bot's ID and is not
/// one of these.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chat {
    pub id: String,
    /// "group" or "channel".
    pub kind: String,
    pub name: String,
    /// One emoji, or empty.
    pub icon: String,
    /// What the chat is for. Its bots get this with their instructions.
    pub purpose: String,
    /// Bot IDs. The first one is the lead bot, which answers a prompt with no mention.
    pub bots: Vec<String>,
    pub archived: bool,
    pub unread: bool,
    /// "working", "waiting", "interrupted", or "idle".
    pub state: String,
    /// Approvals and tasks of this chat that wait for the person.
    pub needs: usize,
    /// The wake word is taught.
    pub has_word: bool,
}

/// Work that a bot told the person about.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Task {
    pub id: i64,
    pub bot: String,
    pub chat: String,
    /// The last turn that worked on it. `retry` takes it.
    pub turn: i64,
    pub title: String,
    /// "working", "needs_input", "review", "failed", or "resolved".
    pub state: String,
    pub message: String,
    /// The task failed because its turn failed or stopped, so the turn can run again.
    pub can_retry: bool,
    pub created: u64,
    pub updated: u64,
}

/// A text that a bot or the person writes and keeps.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Page {
    pub id: i64,
    /// Empty after its bot is deleted.
    pub bot: String,
    pub title: String,
    /// "doc", "plan", "brief", or "dashboard".
    pub kind: String,
    /// Markdown. A list of pages has only the start of it.
    pub body: String,
    /// Goes up with each save. A save from an old revision is refused.
    pub revision: i64,
    pub updated: u64,
    /// The chat where the bot made it.
    pub chat: String,
}

/// What the person wrote about a part of a page.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Comment {
    pub id: i64,
    pub page: i64,
    /// The words that the person selected, as the page showed them.
    pub quote: String,
    /// Which one it is when the page has the same words more than once. 0 is the first.
    pub place: u32,
    pub text: String,
    /// "sent", "answered", "failed", or "gone" when its message is not in the history any more.
    pub state: String,
    /// The turn that answers it, and the chat of that turn.
    pub turn: i64,
    pub chat: String,
    pub created: u64,
}

/// Work that a bot suggests. It starts only when the person says so.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Idea {
    pub id: i64,
    pub bot: String,
    pub title: String,
    pub why: String,
    /// The exact prompt that Start sends.
    pub prompt: String,
    pub created: u64,
}

/// A turn that ended while the person was away.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Finished {
    pub turn: i64,
    pub chat: String,
    pub bot: String,
    /// The start of the prompt, or of the reply when the bot spoke first.
    pub title: String,
    pub failed: bool,
}

/// What the person finds when they are back.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Back {
    /// When they left.
    pub since: u64,
    /// The newest first.
    pub finished: Vec<Finished>,
}

/// Instructions that the person runs by name.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Skill {
    /// Lowercase letters, digits, and hyphens, such as "weekly-report".
    pub name: String,
    pub description: String,
    pub instructions: String,
    /// The bots that can run it. Empty means all bots.
    pub bots: Vec<String>,
    /// A skill that Crewdy finds on disk stays off until the person turns it on.
    pub on: bool,
    /// The app or the agent that it comes from. Empty for a skill of Crewdy, which the person can edit.
    pub source: String,
    /// An app wrote it, and not the person.
    pub from_app: bool,
}

/// An app that the person connected: one MCP server. Bots reach it only through Crewdy.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct App {
    /// Short, such as "linear". The name of each of its tools starts with it.
    pub id: String,
    pub name: String,
    pub description: String,
    /// An image as a data URL, or empty.
    pub icon: String,
    /// Where it comes from: an app source, "Claude Code", or "Codex". Empty when the person added it.
    pub source: String,
    /// It runs a program on this computer.
    pub local: bool,
    /// The web address, or the whole command.
    pub place: String,
    /// The folder where a local app starts, or empty when it is the app's own data folder.
    pub folder: String,
    /// "connected", "approve" (the person must approve the command), "secrets" (values are missing), "sign_in", or
    /// "failed".
    pub state: String,
    /// Why it failed, or empty.
    pub problem: String,
    /// The names of the values that the person must type, such as an API key.
    pub secrets: Vec<String>,
    /// The names in `secrets` that have a value. Crewdy never shows a value again.
    pub saved: Vec<String>,
    /// The bots that can use it.
    pub bots: Vec<String>,
    pub tools: Vec<AppTool>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppTool {
    pub name: String,
    pub description: String,
    /// "read" runs at once, and "write" asks the person first. Empty is new: no bot sees it until the person picks one.
    pub class: String,
    /// The app says that this tool changes nothing. It is only a hint.
    pub says_read: bool,
    /// The bots that must not use it.
    pub off_for: Vec<String>,
    /// Why it asks each time, also as "read": "delete", "message", "money", "password", or "change", where a rule can allow
    /// one exact call. Empty when it does not.
    pub always: String,
}

/// An app that an app source offers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CatalogApp {
    pub source: i64,
    /// Its folder in the source. `connect_app` takes it with the source.
    pub folder: String,
    pub name: String,
    pub description: String,
    pub icon: String,
    pub categories: Vec<String>,
    pub keywords: Vec<String>,
    pub prompts: Vec<String>,
    pub requirements: Vec<String>,
    pub limitations: Vec<String>,
    /// It runs a program on this computer.
    pub local: bool,
    /// The web address or the whole command of each of its servers.
    pub places: Vec<String>,
    /// The IDs of its connections.
    pub connected: Vec<String>,
    /// What Crewdy could not read in it, or empty.
    pub problem: String,
}

/// A git repository or a folder on this computer that has apps.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSource {
    pub id: i64,
    pub place: String,
    /// The version of a git source, or empty.
    pub commit: String,
    pub problem: String,
}

/// What `list_apps` gives.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Apps {
    pub connected: Vec<App>,
    pub catalog: Vec<CatalogApp>,
    pub sources: Vec<AppSource>,
}

/// An agent outside Crewdy, such as Claude Code in a terminal, that can talk to some of the bots.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutsideAgent {
    pub id: i64,
    pub name: String,
    /// "read" sees the bots and what they do. "ask" can also give them a task.
    pub level: String,
    /// The bots that it can reach.
    pub bots: Vec<String>,
    /// Off keeps its settings, and refuses each of its calls.
    pub on: bool,
    pub created: u64,
    /// The time of its last call, or 0.
    pub used: u64,
}

/// A skill, a memory file, or an MCP server that the person already set up in Claude Code or Codex.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SetupItem {
    pub key: String,
    /// "skill", "memory", or "server".
    pub kind: String,
    pub name: String,
    /// "Claude Code", "Codex", or "Shared".
    pub agent: String,
    pub path: String,
    /// The web address or the whole command of a server, or empty.
    pub place: String,
    /// The ID of the app that this server became, or empty.
    pub app: String,
    /// The bots that can use it.
    pub bots: Vec<String>,
    /// Why Crewdy cannot use it, or empty.
    pub problem: String,
}

/// The letter mascot of a bot. The image is frontend/src/brand/mascot/<letter>/<color>.webp.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mascot {
    pub letter: String,
    pub color: String,
    /// The mascot's color, for the parts of the window that belong to this bot.
    pub hex: String,
}

/// A fact about the person that bots remember.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    pub id: i64,
    pub text: String,
    /// One bot ID, or none for all bots.
    pub bot: Option<String>,
    /// "you", "bot", or "learned".
    pub author: String,
    /// The ID of the chat that it came from, or empty when the person typed it.
    pub source: String,
    /// The words of the person that this memory comes from.
    pub evidence: String,
    pub time: u64,
    /// False waits for the person's yes. Only a confirmed memory goes to a bot.
    pub confirmed: bool,
    /// Bots that must not get this memory.
    pub off_for: Vec<String>,
}

/// Work that a bot does on a schedule.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Routine {
    pub id: i64,
    pub bot: String,
    pub name: String,
    pub instruction: String,
    /// The steps that the person taught by doing them once in the browser of the bot, one on each line, or empty.
    pub steps: String,
    /// A cron line with 5 fields, in local time. Empty when `at` has the time.
    pub schedule: String,
    /// The local date and time of work that runs one time only, such as "2027-01-02 09:30", or empty.
    pub at: String,
    /// A run with nothing to report leaves no message in the chat.
    pub quiet: bool,
    pub on: bool,
    /// "routine", "brief" (once a day, when the person is there), "tracker" (only when a web page changes), or
    /// "reminder" (Crewdy tells the person the instruction itself, with no agent).
    pub kind: String,
    /// The page that a tracker watches. Its instruction says what to look for.
    pub url: String,
    /// How a tracker or a reminder tells the person: "info", "notice", or "urgent".
    pub level: String,
    /// Why the last check of the page failed, or empty.
    pub problem: String,
    /// How the last run ended, as in `Run::status`, or empty.
    pub status: String,
    pub next: u64,
    /// The time of the last run, or 0.
    pub last: u64,
}

/// One run of a routine. The run is also an exchange in the bot's chat.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    /// The ID of the exchange. `retry` takes it.
    pub turn: i64,
    pub routine: i64,
    pub time: u64,
    /// The same states as in `Exchange::status`, or "quiet" when the bot had nothing to report.
    pub status: String,
    /// Why the run was not at its time, or empty.
    pub note: String,
    pub result: String,
    pub error: String,
}

/// One bot, as the sidebar and the chat show it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BotView {
    /// Never changes, so a rename keeps the chat.
    pub id: String,
    /// The name that Crewdy shows. It is also the wake word.
    pub name: String,
    pub harness: String,
    pub harness_name: String,
    /// The model and the effort that the person chose, or empty for the default of the agent.
    pub model: String,
    pub effort: String,
    pub mascot: Mascot,
    /// The time of the last avatar change, or none for the mascot.
    pub avatar: Option<u64>,
    /// The voice that reads the replies. None is the voice in the settings.
    pub voice: Option<String>,
    pub speed: f32,
    /// Why the name cannot be a wake word, if it cannot.
    pub name_problem: Option<String>,
    /// The wake word is taught.
    pub has_word: bool,
    pub primary: bool,
    pub pinned: bool,
    pub hidden: bool,
    pub unread: bool,
    pub role: String,
    /// "working", "waiting", "interrupted", or "idle".
    pub state: String,
    /// Approvals and tasks that wait for the person.
    pub needs: usize,
    /// An urgent message of this bot is spoken in quiet hours too.
    pub breaks_quiet: bool,
    /// The preset of the limits that hold for this bot: "strict", "standard", or "open".
    pub sandbox: String,
    /// Crewdy asks this bot once a day for work that it could do.
    pub suggests: bool,
}

/// The Telegram bot that brings the messages from the phone of the person.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Phone {
    /// The name of the Telegram bot. Empty when none is connected.
    pub name: String,
    /// The first name of the account that can write. Empty before it sent the code.
    pub person: String,
    /// The code that the person must send now, or empty.
    pub code: String,
    /// Why messages do not come or go now, or empty.
    pub problem: String,
    /// Reminders, notices, and actions that wait also go to the phone.
    pub notices: bool,
}

/// Everything that the window shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    /// The ID of the bot or chat on screen, or empty when there are none.
    pub page: String,
    /// In sidebar order: the primary bot, then pinned bots, then the others.
    pub bots: Vec<BotView>,
    /// Groups and channels, in the order added.
    pub chats: Vec<Chat>,
    /// The mascot colors that a bot can have: the name and the hex value.
    pub colors: Vec<(String, String)>,
    pub harnesses: Vec<Harness>,
    /// The speech models are installed.
    pub models: bool,
    /// The download of the speech models, or none when it does not run and did not fail.
    pub models_fetch: Option<ModelsFetch>,
    /// A voice print exists.
    pub voice: bool,
    /// The sentence to read aloud, so voice match works better. None when the voice print has no name yet.
    pub sentence: Option<String>,
    /// The voice print has the sentence.
    pub sentence_read: bool,
    /// Status, last prompt, last reply, and prompts this week.
    pub lines: [String; LINES],
    /// The exchanges of each chat by its ID, oldest first. The open chat has its newest ones, up to `PAGE_SIZE`.
    /// Each other chat has only its last one. `history_page` reads older ones.
    pub history: HashMap<String, Vec<Exchange>>,
    pub listening: bool,
    /// The bot or chat that Crewdy reads aloud now.
    pub speaking: Option<String>,
    /// The chat that can be answered now with no wake name, after its bot spoke.
    pub answering: Option<String>,
    /// The person holds the key to speak a text in any app.
    pub typing: bool,
    /// A picture of the screen waits for the quick chat, which gets it with `take_picture`.
    pub picture: bool,
    /// Crewdy stopped with an error the last time, and the person can report it.
    pub crashed: bool,
    pub approvals: Vec<Approval>,
    /// Sign-ins that wait for the person.
    pub logins: Vec<Login>,
    /// Memories that a bot proposed and that wait for the person's yes.
    pub proposals: Vec<Memory>,
    /// Approvals and tasks that wait for the person, in all chats.
    pub needs: usize,
    /// The person said that they are away.
    pub away: bool,
    /// What happened while the person was away, until they close it.
    pub back: Option<Back>,
}

/// How far the download of the speech models is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelsFetch {
    /// Bytes.
    pub done: u64,
    pub total: u64,
    /// Why it stopped. Empty while it runs.
    pub problem: String,
}

/// The newest exchanges of the open chat in a `View`, and the size of one `history_page`.
pub const PAGE_SIZE: usize = 100;

/// App settings that are not about one bot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub launch_at_login: bool,
    pub menu_bar: bool,
    /// "system", "light", or "dark".
    pub appearance: String,
    /// The voice for a bot that has none of its own. None is the system voice.
    pub voice: Option<String>,
    pub speed: f32,
    pub speak_replies: bool,
    pub listening: bool,
    pub wake_sound: bool,
    /// How long the person can answer a spoken line with no wake name. 0 is off.
    pub follow_up_seconds: u32,
    /// The person can speak over a bot, which stops the bot and listens.
    pub cut_in: bool,
    pub audit_days: u32,
    /// 0 keeps the history until the person deletes it.
    pub history_days: u32,
    /// Crewdy finds new memories in what the person writes. This uses a little of the plan of the bot's agent.
    pub learn_memories: bool,
    /// Quiet hours in local time, such as "22:00" to "07:00". Nothing that a bot starts makes a sound then. Empty is off.
    pub quiet_from: String,
    pub quiet_to: String,
    /// The most messages in an hour that bots say aloud before the person asks.
    pub spoken_per_hour: u32,
    /// Bots can use what the person set up in Claude Code and Codex. Each item still needs a yes for each bot.
    pub setup_skills: bool,
    pub setup_memory: bool,
    pub setup_servers: bool,
    /// The limits of every bot that has none of its own.
    pub sandbox: Sandbox,
    /// Crewdy offers to send a report after an error.
    pub bug_reports: bool,
    /// The bots show at the notch while they work. macOS only.
    pub island: bool,
    /// The keys that open the quick chat from any app, such as "ctrl+option+space", or empty. With Shift they also pick a part
    /// of the screen. macOS only.
    pub quick_keys: String,
    /// The key to hold and speak a text in any app: "fn", "right_option", or empty. macOS only.
    pub hold_key: String,
    /// While the person is away, more actions ask and no bot starts new scheduled work.
    pub stricter_away: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            launch_at_login: false,
            menu_bar: true,
            appearance: "system".into(),
            voice: None,
            speed: 1.0,
            speak_replies: true,
            listening: true,
            wake_sound: true,
            follow_up_seconds: 8,
            cut_in: true,
            audit_days: 90,
            history_days: 0,
            learn_memories: true,
            quiet_from: String::new(),
            quiet_to: String::new(),
            spoken_per_hour: 6,
            setup_skills: false,
            setup_memory: false,
            setup_servers: false,
            sandbox: Sandbox::default(),
            bug_reports: true,
            island: true,
            quick_keys: "ctrl+option+space".into(),
            hold_key: String::new(),
            stricter_away: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct About {
    pub version: String,
    pub data_folder: String,
    /// Crewdy can show the island, take keys from any app, and type in other apps.
    pub desk: bool,
}

/// The island at the notch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Island {
    /// The mouse is on it, so it shows its list.
    pub open: bool,
    /// The size of the notch in points. 0 on a screen with none.
    pub notch_width: f64,
    pub notch_height: f64,
}

/// A picture of a part of the screen.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Picture {
    pub name: String,
    /// The PNG in Base64.
    pub data: String,
}

/// The path of the WebSocket on the Crewdy server.
pub const SOCKET_PATH: &str = "/ws";

/// The first message from a client on the WebSocket. The server closes the socket if the token is wrong.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub token: String,
}

/// A client asks the server to run one command. `args` holds the named arguments, as in Tauri's `invoke`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    pub cmd: String,
    #[serde(default)]
    pub args: serde_json::Value,
}

/// The server answers a request with the same `id`. Exactly one of `ok` and `error` is set.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ok: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The server sends an event to every client, such as `CHANGED`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub event: String,
    #[serde(default)]
    pub payload: serde_json::Value,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_files_get_the_new_defaults() {
        let settings: Settings =
            serde_json::from_str(r#"{"appearance":"dark","tunnel_url":"https://old.example"}"#).unwrap();
        assert_eq!(settings.appearance, "dark");
        assert!(settings.listening && settings.speak_replies && settings.menu_bar);
    }

    #[test]
    fn an_old_exchange_without_choices_reads() {
        let exchange: Exchange = serde_json::from_str(r#"{"time":1,"prompt":"hi","answer":"yo"}"#).unwrap();
        assert_eq!((exchange.choices.len(), exchange.answered), (0, 0));
    }

    #[test]
    fn a_reply_carries_ok_or_error() {
        let ok = Reply { id: 1, ok: Some(serde_json::json!("bot-1")), error: None };
        assert_eq!(serde_json::to_string(&ok).unwrap(), r#"{"id":1,"ok":"bot-1"}"#);
        let request: Request = serde_json::from_str(r#"{"id":2,"cmd":"view"}"#).unwrap();
        assert_eq!((request.cmd.as_str(), request.args.is_null()), ("view", true));
    }
}
