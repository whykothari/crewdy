//! Every command that a frontend can run, in one place. The desktop app and `crewdy serve --test` both call
//! `Crewdy::call`, so a test in a browser runs the same code as the app. What differs between hosts, such as
//! the clipboard, the tray, and sounds, goes through the `Host` trait.

use crate::approvals::{self, Approvals};
use crate::apps;
use crate::away::Away;
use crate::attached::{self, Drafts, Waiting};
use crate::browser::{Browsers, Logins};
use crate::calls::Calls;
use crate::connect::Connections;
use crate::db::Db;
use crate::desk::{Held, Hold};
use crate::platform::{self, Sound};
use crate::speech::{ANSWER_MATCH, Engine, Event, Listener, SENTENCE, VOICE_MATCH, VOICE_MODEL_SIZE, voice_model};
use crate::state::{self, Bot, State};
use crate::talk::{self, Conversation, Next, Talk, Talks};
use crate::turns::{Queue, USER, work_folder};
use crate::gateway::Gateway;
use crate::harness::Stop;
use crate::memory::{self, New};
use crate::outside::{self, Limits};
use crate::phone::{self, PhoneLine};
use crate::{
    Result, audit, avatars_dir, bot_dir, browser, bugs, catalog, chats, comments, data_dir, drafts, forms, harness, history, ideas, mascot, models_dir, only_mine, pages, profile,
    routines, sandbox, settings, setup, side, skills, state_path, tasks,
};
use crewdy_protocol::{
    About, Approval, Apps, BotView, CHANGED, Chat, Exchange, Harness, ImportBot, LINES, Memory, Model, ModelsFetch, Picture, Routine, Sandbox, Settings, Skill, TRAINING, View,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

pub const STATUS: usize = 0;
pub const PROMPT: usize = 1;
pub const REPLY: usize = 2;
pub const WEEK: usize = 3;
/// How often a paused Crewdy checks whether it must open the microphone again.
const MIC_IDLE: Duration = Duration::from_millis(200);
/// How often Crewdy looks whether the speech models came.
const MODELS_CHECK: Duration = Duration::from_secs(1);
/// Deleting a bot waits this long for its agent to end.
const STOP_WAIT: Duration = Duration::from_secs(5);
const STOP_CHECK: Duration = Duration::from_millis(50);
pub const TAKES: usize = 5;
/// A take starts at the tone, so it leaves time to react before the name.
pub const TAKE_SECONDS: usize = 3;
/// Time to read the sentence of the voice print aloud.
pub const SENTENCE_SECONDS: usize = 8;
const SPOKEN_TEXT_LIMIT: usize = 600;
/// The choice after a new bot said what it learned about the person. It is the yes for those memories.
const MEMORIES_OK: &str = "sounds right";
/// Room for a typed prompt and the text files attached to it.
const TYPED_LIMIT: usize = 20_000;
/// Teach a task: the spoken steps go to the bot with this request in front.
const TASK_PROMPT: &str = "Learn this task. When I ask for it by name later, do it the same way, \
    and ask me about any step that is not clear. The task: ";
const IMAGE_LIMIT: usize = 2 * 1024 * 1024;
const PNG_START: &[u8] = b"\x89PNG\r\n\x1a\n";
/// Support links. Replace them when the Crewdy site is live.
const LINKS: [(&str, &str); 2] = [("help", "https://crewdy.example/help"), ("privacy", "https://crewdy.example/privacy")];

/// What the place that runs Crewdy does for it. The desktop app is one host. The test server is another, which
/// plays no sound, says nothing aloud, and keeps the clipboard in memory.
pub trait Host: Send + Sync {
    /// Sends an event to every connected window and client.
    fn emit(&self, event: &str, payload: Value);
    fn copy(&self, text: String) -> Result<()>;
    fn quit(&self);
    fn version(&self) -> String;
    /// A status line changed. The desktop app shows it in the menu bar menu.
    fn line_changed(&self, _line: usize, _text: &str) {}
    /// The view was read. The desktop app names the primary bot in the menu bar menu, and shows how much waits for the
    /// person.
    fn view_read(&self, _state: &State, _needs: usize) {}
    /// The settings changed. The desktop app shows or hides the tray icon and sets the theme.
    fn settings_changed(&self, _settings: &Settings) {}
    /// True when the person can see the open page now, so a new reply there is read.
    fn page_in_view(&self) -> bool {
        true
    }
    fn play(&self, sound: Sound) {
        platform::play(sound);
    }
    /// Reads text aloud after the lines before it. It calls `changed` when a line starts and when the last one ends.
    fn speak(&self, text: &str, voice: Option<&str>, speed: f32, changed: Box<dyn Fn() + Send>) -> std::io::Result<()> {
        platform::speak(text, voice, speed, changed)
    }
    fn voices(&self) -> Vec<String> {
        platform::voices()
    }
    /// Whether the microphone gives sound.
    fn check_microphone(&self) -> Result<()> {
        platform::check_mic()
    }
    fn screen_locked(&self) -> bool {
        platform::screen_locked()
    }
    /// Shows a system notification.
    fn notify(&self, title: &str, text: &str) {
        platform::notify(title, text);
    }
    /// The folder for files that the person exports.
    fn export_folder(&self) -> PathBuf {
        platform::downloads()
    }
    fn open(&self, url: &str) -> std::io::Result<()> {
        platform::open(url)
    }
    /// Shows a file in the file manager of the system. It must not open the file.
    fn show_in_folder(&self, path: &Path) -> std::io::Result<()> {
        platform::show_in_folder(path)
    }
    /// Shows the folder window of the system. None when the person cancels it.
    fn pick_folder(&self) -> Result<Option<String>> {
        platform::pick_folder()
    }
    fn set_launch_at_login(&self, on: bool) -> std::io::Result<()> {
        platform::set_launch_at_login(on)
    }
    /// Whether this Crewdy can show the island, take keys from any app, and type in other apps.
    fn has_desk(&self) -> bool {
        false
    }
    /// Whether the system lets Crewdy type in other apps.
    fn can_type(&self) -> bool {
        false
    }
    /// Shows where the person lets Crewdy type in other apps.
    fn ask_to_type(&self) {}
    /// Whether the system says that a password box has the keys now.
    fn in_password_box(&self) -> bool {
        false
    }
    /// Types a text in the app in front.
    fn type_text(&self, _text: &str) -> Result<()> {
        Err("Crewdy cannot type in other apps on this computer.".into())
    }
    /// A picture of the part of the screen that the person picks, as PNG. None when they cancel it.
    fn pick_screen(&self) -> Result<Option<Vec<u8>>> {
        platform::pick_screen()
    }
    /// Shows the main window, also from the quick chat and the island.
    fn show_app(&self) {}
    fn hide_quick(&self) {}
    /// The size of the part of the island that shows now. The mouse works only there.
    fn island_shape(&self, _width: f64, _height: f64) {}
    /// Where the messages of the phone come from. Only the test server has another place.
    fn telegram(&self) -> String {
        "https://api.telegram.org".into()
    }
    /// Whether a bot's browser can open pages of this computer. Only the test server says yes, for the pages of the tests.
    fn opens_local_pages(&self) -> bool {
        false
    }
}

pub struct Crewdy {
    pub(crate) host: Box<dyn Host>,
    pub(crate) db: Db,
    pub(crate) queue: Queue,
    pub(crate) approvals: Approvals,
    pub gateway: Gateway,
    pub(crate) connections: Connections,
    pub(crate) calls: Calls,
    pub(crate) limits: Limits,
    pub(crate) browsers: Browsers,
    pub(crate) logins: Logins,
    pub(crate) away: Away,
    /// Holds the rounds of ideas to one at a time.
    pub(crate) rounds: Mutex<()>,
    /// Ends the quiet work, such as finding new memories, when Crewdy quits.
    pub(crate) quiet: Stop,
    /// The agents as the last check found them.
    harnesses: Mutex<Vec<Harness>>,
    /// The models of each agent that the window asked for, by the ID of the agent.
    agent_models: Mutex<HashMap<String, Vec<Model>>>,
    drafts: Drafts,
    /// Commands run in parallel, so each load, change, and save of state.json or settings.json holds this. The
    /// file stays the only copy of the state.
    files: Mutex<()>,
    lines: Mutex<[String; LINES]>,
    voices: OnceLock<Vec<String>>,
    /// While a wake name is taught, the microphone audio goes here and not to the wake word model.
    training: Mutex<Option<Sender<Vec<f32>>>>,
    rate: OnceLock<i32>,
    /// False while the person pauses listening in Settings.
    listening: AtomicBool,
    /// A bot whose next prompt the person starts with the microphone button, with no wake word.
    dictate: Mutex<Option<String>>,
    /// Another screen, such as Tasks, covers the open chat.
    covered: AtomicBool,
    /// The next spoken prompt is a task to learn, from Teach a task.
    task: AtomicBool,
    /// When bots spoke before the person asked, in the last hour.
    pub(crate) spoken: Mutex<Vec<Instant>>,
    /// What bots said aloud, so an answer with no wake name goes to the right chat.
    pub(crate) talks: Mutex<Talks>,
    /// The chat that can be answered now with no wake name.
    answering: Mutex<Option<String>>,
    pub(crate) models_fetch: Mutex<Option<ModelsFetch>>,
    pub(crate) hold: Hold,
    /// The part of the screen that waits for the quick chat.
    pub(crate) picture: Mutex<Option<Picture>>,
    pub(crate) phone: PhoneLine,
}

pub fn listen_label(listening: bool) -> &'static str {
    if listening {
        "Pause Listening"
    } else {
        "Resume Listening"
    }
}

/// The status line when no prompt waits. It says whether Crewdy hears wake names.
/// The window knows these two texts, as `IDLE_LINES` in app.js.
fn idle_status(listening: bool) -> String {
    (if listening {
        "Say a bot’s name to talk"
    } else {
        "Wake names paused"
    })
    .into()
}

fn week_line(count: usize) -> String {
    match count {
        0 => "No prompts this week".into(),
        1 => "1 prompt this week".into(),
        _ => format!("{count} prompts this week"),
    }
}

pub fn talk_label(state: &State) -> String {
    state
        .primary
        .as_deref()
        .and_then(|id| state.bot(id))
        .map_or_else(
            || "Choose a Primary Bot…".into(),
            |bot| format!("Talk to {}", bot.name),
        )
}

/// The avatar file of a bot in the state. A client sends the id, so an unknown id gets no path: a made-up id such
/// as `../x` must not reach a file outside the avatars folder.
fn avatar_path(state: &State, id: &str) -> Result<PathBuf> {
    let bot = state.bot(id).ok_or_else(|| format!("no bot {id}"))?;
    Ok(avatars_dir().join(format!("{}.png", bot.id)))
}

/// The part of a text that Crewdy reads aloud.
fn spoken_text(text: &str) -> String {
    text.chars().take(SPOKEN_TEXT_LIMIT).collect()
}

/// A text that the person typed, when it is not empty and not too long.
fn typed(text: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Type a prompt first".into());
    }
    if text.chars().count() > TYPED_LIMIT {
        return Err(format!("Use {TYPED_LIMIT} characters or fewer").into());
    }
    Ok(text.into())
}

fn sentence(text: &str) -> String {
    let lower = text.to_lowercase();
    let mut chars = lower.chars();
    chars.next().map_or(String::new(), |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// What a bot does now, from its queue, its approvals, and its last turn.
fn bot_state(working: bool, needs: usize, last: Option<&Exchange>) -> String {
    let state = if needs > 0 {
        "waiting"
    } else if working {
        "working"
    } else if last.is_some_and(|turn| turn.status == "interrupted") {
        "interrupted"
    } else {
        "idle"
    };
    state.into()
}

fn bot_view(state: &State, bot: &Bot) -> BotView {
    BotView {
        id: bot.id.clone(),
        name: bot.name.clone(),
        harness: bot.harness.clone(),
        harness_name: harness::find(&bot.harness)
            .map_or_else(|| bot.harness.clone(), |h| h.name().into()),
        model: bot.model.clone(),
        effort: bot.effort.clone(),
        mascot: mascot::of(bot),
        avatar: bot.avatar,
        voice: bot.voice.clone(),
        speed: bot.speed.unwrap_or(1.0),
        name_problem: state.check_name(&bot.id, &bot.name).err().map(|e| e.to_string()),
        has_word: state.has_word(&bot.name),
        primary: state.primary.as_deref() == Some(bot.id.as_str()),
        pinned: bot.pinned,
        hidden: bot.hidden,
        unread: bot.unread,
        role: bot.role.clone(),
        state: bot_state(false, 0, None),
        needs: 0,
        breaks_quiet: bot.breaks_quiet,
        suggests: false,
        sandbox: sandbox::of(bot).preset,
    }
}

/// A file name from a bot name, which has letters and spaces only.
pub fn file_name(name: &str, end: &str) -> String {
    let safe: String = name.chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).collect();
    format!("Crewdy {}{end}", safe.trim())
}

/// Reads one named argument. A missing argument reads as JSON null, so an `Option` argument can be left out.
fn arg<T: DeserializeOwned>(args: &Value, name: &str) -> Result<T> {
    let value = args.get(name).cloned().unwrap_or(Value::Null);
    serde_json::from_value(value).map_err(|e| format!("Bad argument {name}: {e}").into())
}

fn done() -> Result<Value> {
    Ok(Value::Null)
}

impl Crewdy {
    /// Makes the one Crewdy of this program. It lives until the program ends, so the thread that waits for a
    /// reply can hold it.
    pub fn start(host: Box<dyn Host>) -> Result<&'static Self> {
        let settings = settings::load();
        let db = Db::open(&data_dir().join("crewdy.db"))?;
        if let Err(error) = history::import_json(&db, &data_dir().join("history.json")) {
            // The old file stays, so the next start tries again.
            eprintln!("Crewdy could not read the old chats: {error}");
        }
        harness::clean_up();
        forms::clean_up();
        routines::look_again(&db, None)?;
        let cut_off = phone::open_turns(&db)?;
        let interrupted = history::interrupt_open(&db)?;
        tasks::fail_open(&db)?;
        attached::clean_up();
        attached::with_copies(&db, || history::prune(&db, settings.history_days))?;
        audit::prune(&db, settings.audit_days)?;
        let crewdy: &'static Self = Box::leak(Box::new(Self {
            host,
            db,
            queue: Queue::default(),
            approvals: Approvals::default(),
            gateway: Gateway::default(),
            connections: Connections::default(),
            calls: Calls::default(),
            limits: Limits::default(),
            browsers: Browsers::default(),
            logins: Logins::default(),
            away: Away::default(),
            rounds: Mutex::default(),
            quiet: Stop::default(),
            harnesses: Mutex::new(harness::unchecked()),
            agent_models: Mutex::default(),
            drafts: Drafts::default(),
            files: Mutex::default(),
            lines: Mutex::new(
                [
                    "Starting",
                    "No prompts yet",
                    "No replies yet",
                    "No prompts this week",
                ]
                .map(String::from),
            ),
            voices: OnceLock::new(),
            training: Mutex::default(),
            rate: OnceLock::new(),
            listening: AtomicBool::new(settings.listening),
            dictate: Mutex::default(),
            covered: AtomicBool::new(false),
            task: AtomicBool::new(false),
            spoken: Mutex::default(),
            talks: Mutex::default(),
            answering: Mutex::default(),
            models_fetch: Mutex::default(),
            hold: Hold::default(),
            picture: Mutex::default(),
            phone: PhoneLine::default(),
        }));
        if interrupted > 0 {
            crewdy.host.notify("Crewdy", "A bot was interrupted. Open its chat to try again.");
        }
        crewdy.note_voice_model()?;
        thread::spawn(|| crewdy.check_harnesses());
        thread::spawn(|| crewdy.keep_schedule());
        crewdy.tell_cut_off(&cut_off);
        thread::spawn(|| crewdy.keep_phone());
        thread::spawn(|| crewdy.keep_writing());
        Ok(crewdy)
    }

    /// Older versions of Crewdy did not write down which voice model made a print. It is the one that is here now, and a later
    /// one must not use that print.
    fn note_voice_model(&self) -> Result<()> {
        let model = voice_model(&models_dir());
        let state = State::load(&state_path()).unwrap_or_default();
        if state.voice_model > 0 || !state.knows_voice(model) {
            return Ok(());
        }
        self.change_state(|state| {
            state.voice_model = model;
            Ok(())
        })
    }

    pub fn lines(&self) -> [String; LINES] {
        self.lines.lock().unwrap().clone()
    }

    pub fn listening(&self) -> bool {
        self.listening.load(Ordering::Relaxed)
    }

    /// Runs one command from a frontend. These are all the commands there are.
    pub fn call(&'static self, cmd: &str, args: &Value) -> Result<Value> {
        match cmd {
            "view" => Ok(serde_json::to_value(self.view())?),
            "open_page" => {
                let page: Option<String> = arg(args, "bot")?;
                self.covered.store(page.is_none(), Ordering::Relaxed);
                page.map_or(Ok(()), |page| self.open_page(page)).and_then(|()| done())
            }
            "save_chat" => Ok(json!(self.save_chat(&arg::<Chat>(args, "chat")?)?)),
            "archive_chat" => {
                chats::set_archived(&self.db, &arg::<String>(args, "chat")?, arg(args, "archived")?)?;
                self.changed();
                done()
            }
            "remove_chat" => self.remove_chat(&arg::<String>(args, "chat")?).and_then(|()| done()),
            "list_tasks" => Ok(serde_json::to_value(tasks::list(&self.db)?)?),
            "resolve_task" => {
                tasks::resolve(&self.db, arg(args, "id")?, arg(args, "resolved")?)?;
                self.changed();
                done()
            }
            "list_pages" => Ok(serde_json::to_value(pages::list(&self.db, arg::<Option<String>>(args, "bot")?.as_deref())?)?),
            "read_page" => Ok(serde_json::to_value(pages::get(&self.db, arg(args, "id")?)?)?),
            "save_page" => {
                let (title, body): (String, String) = (arg(args, "title")?, arg(args, "body")?);
                let revision = pages::save(&self.db, arg(args, "id")?, &title, &body, arg(args, "revision")?)?;
                self.changed();
                Ok(json!(revision))
            }
            "page_versions" => Ok(serde_json::to_value(pages::revisions(&self.db, arg(args, "id")?)?)?),
            "comment_page" => {
                let (quote, text): (String, String) = (arg(args, "quote")?, arg(args, "text")?);
                Ok(json!(self.comment(arg(args, "page")?, &quote, arg(args, "place")?, &text)?))
            }
            "page_comments" => Ok(serde_json::to_value(comments::list(&self.db, arg(args, "page")?)?)?),
            "delete_comment" => {
                comments::delete(&self.db, arg(args, "id")?)?;
                self.changed();
                done()
            }
            "list_ideas" => Ok(serde_json::to_value(ideas::open(&self.db)?)?),
            "set_suggests" => {
                let bot: String = arg(args, "bot")?;
                State::load(&state_path())?.bot(&bot).ok_or("This bot is not in your crew")?;
                ideas::set_on(&self.db, &bot, arg(args, "on")?)?;
                self.changed();
                done()
            }
            "ask_for_ideas" => Ok(json!(self.ask_for_ideas(&arg::<String>(args, "bot")?)?)),
            "start_idea" => Ok(json!(self.start_idea(arg(args, "id")?)?)),
            "drop_idea" => {
                ideas::take(&self.db, arg(args, "id")?, "dropped")?;
                self.changed();
                done()
            }
            "set_away" => self.set_away(arg(args, "on")?).and_then(|()| done()),
            "close_back" => {
                self.close_back();
                done()
            }
            "delete_page" => {
                pages::delete(&self.db, arg(args, "id")?)?;
                self.changed();
                done()
            }
            "list_apps" => {
                let entries = apps::list(&self.db)?;
                let (catalog, sources) = (catalog::list(&self.db, &entries)?, catalog::sources(&self.db)?);
                Ok(serde_json::to_value(Apps { connected: entries.into_iter().map(|entry| entry.app).collect(), catalog, sources })?)
            }
            "add_connection" => {
                let (name, place, secrets): (String, String, Option<Vec<String>>) =
                    (arg(args, "name")?, arg(args, "place")?, arg(args, "secrets")?);
                Ok(serde_json::to_value(self.add_connection(&name, &place, secrets.unwrap_or_default())?)?)
            }
            "connect_app" => Ok(serde_json::to_value(self.connect_app(arg(args, "source")?, &arg::<String>(args, "folder")?)?)?),
            "approve_app" => Ok(serde_json::to_value(self.approve_app(&arg::<String>(args, "app")?, &arg::<String>(args, "place")?)?)?),
            "reconnect_app" => Ok(serde_json::to_value(self.connect(&arg::<String>(args, "app")?)?)?),
            "sign_in_app" => self.sign_in(&arg::<String>(args, "app")?).and_then(|()| done()),
            "stop_sign_in" => {
                self.stop_sign_in(&arg::<String>(args, "app")?);
                done()
            }
            "set_app_secret" => {
                let (app, name, value): (String, String, String) = (arg(args, "app")?, arg(args, "name")?, arg(args, "value")?);
                Ok(serde_json::to_value(self.set_app_secret(&app, &name, &value)?)?)
            }
            "remove_connection" => self.remove_connection(&arg::<String>(args, "app")?).and_then(|()| done()),
            "set_app_bot" => {
                self.set_app_bot(&arg::<String>(args, "app")?, &arg::<String>(args, "bot")?, arg(args, "on")?)?;
                done()
            }
            "set_bot_tool" => {
                let (app, tool, bot): (String, String, String) = (arg(args, "app")?, arg(args, "tool")?, arg(args, "bot")?);
                apps::set_tool(&self.db, &app, &tool, &bot, arg(args, "on")?)?;
                self.changed();
                done()
            }
            "set_tool_class" => {
                apps::set_class(&self.db, &arg::<String>(args, "app")?, &arg::<String>(args, "tool")?, &arg::<String>(args, "class")?)?;
                self.changed();
                done()
            }
            "add_app_source" => self.add_app_source(&arg::<String>(args, "place")?).and_then(|()| done()),
            "remove_app_source" => self.remove_app_source(arg(args, "id")?).and_then(|()| done()),
            "refresh_app_sources" => self.refresh_app_sources().and_then(|()| done()),
            "scan_existing_setup" => Ok(serde_json::to_value(self.scan_setup()?)?),
            "set_existing_setup" => self.set_setup(&arg::<String>(args, "key")?, &arg::<Vec<String>>(args, "bots")?).and_then(|()| done()),
            "phone" => Ok(serde_json::to_value(self.phone_view()?)?),
            "connect_phone" => self.connect_phone(&arg::<String>(args, "key")?).and_then(|()| done()),
            "new_phone_code" => self.new_phone_code().and_then(|()| done()),
            "set_phone_notices" => self.set_phone_notices(arg(args, "on")?).and_then(|()| done()),
            "remove_phone" => self.remove_phone().and_then(|()| done()),
            "list_outside_agents" => Ok(serde_json::to_value(outside::list(&self.db)?)?),
            "add_outside_agent" => {
                self.add_outside_agent(&arg::<String>(args, "name")?, &arg::<String>(args, "level")?, &arg::<Vec<String>>(args, "bots")?)
            }
            "set_outside_agent" => {
                outside::change(&self.db, arg(args, "id")?, &arg::<String>(args, "level")?, &arg::<Vec<String>>(args, "bots")?, arg(args, "on")?)?;
                self.changed();
                done()
            }
            "remove_outside_agent" => {
                outside::remove(&self.db, arg(args, "id")?)?;
                self.changed();
                done()
            }
            "ask_side" => {
                let (chat, id): (String, Option<String>) = (arg(args, "chat")?, arg(args, "side")?);
                Ok(json!(self.ask_side(&chat, id, &arg::<String>(args, "text")?)?))
            }
            "list_side_chats" => Ok(serde_json::to_value(side::list(&self.db, &arg::<String>(args, "chat")?)?)?),
            "delete_side_chat" => {
                let id: String = arg(args, "id")?;
                side::main_of(&id).ok_or("This is no side chat")?;
                self.empty_chat(&id)?;
                self.changed();
                done()
            }
            "list_skills" => Ok(serde_json::to_value(setup::all_skills(&self.db)?)?),
            "save_skill" => skills::save(&self.db, &arg::<Skill>(args, "skill")?).and_then(|()| done()),
            "delete_skill" => skills::delete(&self.db, &arg::<String>(args, "name")?).and_then(|()| done()),
            "set_breaks_quiet" => {
                let on: bool = arg(args, "on")?;
                self.change_bot(&arg::<String>(args, "bot")?, |b| b.breaks_quiet = on)?;
                done()
            }
            "add_bot" => Ok(json!(self.add_bot(&arg::<String>(args, "name")?, &arg::<String>(args, "harness")?)?)),
            "set_harness" => self.set_harness(&arg::<String>(args, "bot")?, &arg::<String>(args, "harness")?).and_then(|()| done()),
            "list_models" => Ok(serde_json::to_value(self.list_models(&arg::<String>(args, "harness")?)?)?),
            "set_model" => {
                self.set_model(&arg::<String>(args, "bot")?, &arg::<String>(args, "model")?, &arg::<String>(args, "effort")?).and_then(|()| done())
            }
            "check_harnesses" => Ok(serde_json::to_value(self.check_harnesses())?),
            "bot_profile" => {
                let bot: String = arg(args, "bot")?;
                let state = State::load(&state_path())?;
                let bot = state.bot(&bot).ok_or("This bot is not in your crew")?;
                Ok(json!({ "role": bot.role, "instructions": profile::instructions(&bot.id) }))
            }
            "set_bot_profile" => {
                let (role, instructions): (String, String) = (arg(args, "role")?, arg(args, "instructions")?);
                self.set_profile(&arg::<String>(args, "bot")?, &role, &instructions).and_then(|()| done())
            }
            "stop_turn" => {
                self.stop_turn(&arg::<String>(args, "chat")?);
                done()
            }
            "retry" => self.retry(arg(args, "turn")?).and_then(|()| done()),
            "history_page" => Ok(serde_json::to_value(history::page(&self.db, &arg::<String>(args, "chat")?, arg(args, "before")?)?)?),
            "search_history" => Ok(serde_json::to_value(history::search(&self.db, &arg::<String>(args, "text")?)?)?),
            "export_chat" => {
                let bot: String = arg(args, "bot")?;
                let name = self.name_of(&bot);
                self.export(&file_name(&name, ".md"), &format!("# {name}\n\n{}", self.transcript(&bot)?))
            }
            "delete_chat" => {
                let bot: String = arg(args, "bot")?;
                self.empty_chat(&bot)?;
                self.changed();
                done()
            }
            "decide_approval" => {
                let changes = arg::<Option<BTreeMap<String, String>>>(args, "changes")?.unwrap_or_default();
                let glance = arg::<Option<bool>>(args, "glance")? == Some(true);
                self.decide(&arg::<String>(args, "id")?, &arg::<String>(args, "decision")?, &changes, glance)?;
                self.changed();
                done()
            }
            // The whole texts of a message, with nothing hidden, when the person wants to change one.
            "approval_fields" => {
                let (approval, input) = self.approvals.draft(&arg::<String>(args, "id")?).ok_or("This action does not wait any more")?;
                let result = "showed the whole text of the message";
                audit::write(&self.db, &audit::Event { bot: &approval.bot, tool: &approval.tool, kind: "decision", input: &approval.detail, result, who: "you" })?;
                Ok(serde_json::to_value(drafts::fields(&input, true))?)
            }
            "list_rules" => Ok(serde_json::to_value(approvals::rules(&self.db, arg::<Option<String>>(args, "bot")?.as_deref())?)?),
            "set_rule" => {
                let (bot, tool, level): (String, String, String) = (arg(args, "bot")?, arg(args, "tool")?, arg(args, "level")?);
                State::load(&state_path())?.bot(&bot).ok_or("This bot is not in your crew")?;
                approvals::set_rule(&self.db, &bot, &tool, &level)?;
                done()
            }
            "remove_rule" => approvals::remove_rule(&self.db, arg(args, "id")?).and_then(|()| done()),
            "audit_page" => {
                let (bot, tool): (Option<String>, Option<String>) = (arg(args, "bot")?, arg(args, "tool")?);
                Ok(serde_json::to_value(audit::page(&self.db, bot.as_deref(), tool.as_deref(), arg(args, "before")?)?)?)
            }
            "start_interview" => {
                let bot: String = arg(args, "bot")?;
                State::load(&state_path())?.bot(&bot).ok_or("This bot is not in your crew")?;
                self.start_interview(&bot).and_then(|()| done())
            }
            "list_memories" => Ok(serde_json::to_value(memory::list(&self.db, arg::<Option<String>>(args, "bot")?.as_deref())?)?),
            "add_memory" => {
                let (bot, text): (Option<String>, String) = (arg(args, "bot")?, arg(args, "text")?);
                memory::add(&self.db, &New { text: &text, bot: bot.as_deref(), author: "you", source: "", evidence: "", confirmed: true, turn: 0 })?;
                self.changed();
                done()
            }
            "edit_memory" => {
                let (memory, text): (Memory, String) = (memory::get(&self.db, arg(args, "id")?)?, arg(args, "text")?);
                memory::edit(&self.db, memory.id, &text)?;
                self.memory_left(&memory, memory.bot.as_deref())
            }
            "confirm_memory" => {
                // A session gets a new line as a note, so it goes on.
                memory::confirm(&self.db, arg(args, "id")?)?;
                self.changed();
                done()
            }
            "delete_memory" => {
                let memory = memory::get(&self.db, arg(args, "id")?)?;
                memory::delete(&self.db, memory.id)?;
                self.memory_left(&memory, memory.bot.as_deref())
            }
            "set_memory_off" => {
                let (memory, bot): (Memory, String) = (memory::get(&self.db, arg(args, "id")?)?, arg(args, "bot")?);
                memory::set_off(&self.db, memory.id, &bot, arg(args, "off")?)?;
                self.memory_left(&memory, Some(&bot))
            }
            "list_routines" => Ok(serde_json::to_value(routines::list(&self.db, arg::<Option<String>>(args, "bot")?.as_deref())?)?),
            "save_routine" => {
                let routine: Routine = arg(args, "routine")?;
                State::load(&state_path())?.bot(&routine.bot).ok_or("This bot is not in your crew")?;
                let id = routines::save(&self.db, &routine)?;
                self.changed();
                Ok(json!(id))
            }
            "delete_routine" => {
                routines::delete(&self.db, arg(args, "id")?)?;
                self.changed();
                done()
            }
            "run_routine" => self.run_routine(&routines::get(&self.db, arg(args, "id")?)?, "You started it").and_then(|()| done()),
            "routine_runs" => Ok(serde_json::to_value(routines::runs(&self.db, arg(args, "id")?)?)?),
            "set_mascot" => {
                let color: String = arg(args, "color")?;
                if !mascot::COLORS.iter().any(|(name, _)| *name == color) {
                    return Err("Crewdy has no such color".into());
                }
                let bot: String = arg(args, "bot")?;
                let _ = std::fs::remove_file(avatar_path(&State::load(&state_path())?, &bot)?);
                self.change_bot(&bot, |b| {
                    b.color = Some(color);
                    b.avatar = None;
                })?;
                done()
            }
            "export_audit" => self.export("Crewdy activity log.csv", &audit::csv(&self.db, |bot| self.name_of(bot))?),
            "set_pinned" => {
                let pinned: bool = arg(args, "pinned")?;
                self.change_bot(&arg::<String>(args, "bot")?, |b| b.pinned = pinned)?;
                done()
            }
            "set_hidden" => {
                let hidden: bool = arg(args, "hidden")?;
                self.change_bot(&arg::<String>(args, "bot")?, |b| b.hidden = hidden)?;
                done()
            }
            "set_unread" => {
                let unread: bool = arg(args, "unread")?;
                self.change_bot(&arg::<String>(args, "bot")?, |b| b.unread = unread)?;
                done()
            }
            "set_primary" => self.set_primary(arg(args, "bot")?).and_then(|()| done()),
            "delete_bot" => self.delete_bot(&arg::<String>(args, "bot")?).and_then(|()| done()),
            "teach_wake_name" => Ok(json!(self.teach(&arg::<String>(args, "bot")?, &arg::<String>(args, "name")?)?)),
            "record_sentence" => self.record_sentence().and_then(|()| done()),
            "stop_teaching" => {
                // Dropping the sender ends the recording with "Cancelled".
                *self.training.lock().unwrap() = None;
                done()
            }
            "set_avatar" => self.set_avatar(&arg::<String>(args, "bot")?, &arg::<String>(args, "png")?).and_then(|()| done()),
            "remove_avatar" => {
                let bot: String = arg(args, "bot")?;
                let _ = std::fs::remove_file(avatar_path(&State::load(&state_path())?, &bot)?);
                self.change_bot(&bot, |b| b.avatar = None)?;
                done()
            }
            "avatar" => Ok(json!(self.avatar(&arg::<String>(args, "bot")?)?)),
            "attach_file" => Ok(serde_json::to_value(self.drafts.add(&arg::<String>(args, "name")?, &arg::<String>(args, "data")?)?)?),
            "drop_attachment" => {
                self.drafts.forget(&[arg(args, "id")?]);
                done()
            }
            "send_prompt" => {
                let files: Option<Vec<String>> = arg(args, "files")?;
                self.send_prompt(arg(args, "bot")?, &arg::<String>(args, "text")?, &files.unwrap_or_default(), arg(args, "again")?).and_then(|()| done())
            }
            "bot_files" => Ok(serde_json::to_value(self.bot_files(&arg::<String>(args, "bot")?)?)?),
            "view_file" => Ok(serde_json::to_value(self.view_file(&arg::<String>(args, "bot")?, &arg::<String>(args, "path")?)?)?),
            "show_file" => self.show_file(&arg::<String>(args, "bot")?, &arg::<String>(args, "path")?).and_then(|()| done()),
            "save_file" => Ok(json!(self.save_file(&arg::<String>(args, "bot")?, &arg::<String>(args, "path")?)?)),
            "show_approval_file" => {
                let file = self.approvals.file(&arg::<String>(args, "id")?).ok_or("This question is gone")?;
                self.host.show_in_folder(&file)?;
                done()
            }
            "dictate" => self.dictate(arg(args, "bot")?, arg::<Option<bool>>(args, "task")?.unwrap_or(false)).and_then(|()| done()),
            "copy_chat" => self.host.copy(self.transcript(&arg::<String>(args, "bot")?)?).and_then(|()| done()),
            "voices" => Ok(json!(self.voices())),
            "set_voice" => self.set_voice(&arg::<String>(args, "bot")?, arg(args, "voice")?, arg(args, "speed")?).and_then(|()| done()),
            "settings" => Ok(serde_json::to_value(settings::load())?),
            "set_settings" => self.set_settings(arg(args, "settings")?).and_then(|()| done()),
            "clear_history" => {
                self.drop_jobs(|_| true, "You cleared the history");
                attached::with_copies(&self.db, || history::clear(&self.db))?;
                self.changed();
                done()
            }
            "open_link" => {
                let name: String = arg(args, "name")?;
                if name == "microphone" {
                    self.host.open(platform::MICROPHONE_PAGE.ok_or("Look for the sound input in your system settings")?)?;
                    return done();
                }
                let (_, url) = LINKS.iter().find(|(n, _)| *n == name).ok_or("Crewdy has no such link")?;
                self.host.open(url)?;
                done()
            }
            "open_url" => self.open_url(&arg::<String>(args, "url")?).and_then(|()| done()),
            "fetch_models" => self.fetch_models().and_then(|()| done()),
            "replace_voice_model" => self.replace_voice_model().and_then(|()| done()),
            "pick_folder" => Ok(json!(self.host.pick_folder()?)),
            "copy_text" => self.host.copy(arg(args, "text")?).and_then(|()| done()),
            "speak_text" => {
                let (bot, text): (String, String) = (arg(args, "bot")?, arg(args, "text")?);
                let state = State::load(&state_path())?;
                if state.bot(&bot).is_some() {
                    // The window shows who speaks. No answer comes to a line that the person chose to hear.
                    self.talks.lock().unwrap().add(Talk { chat: bot.clone(), text: spoken_text(&text), approval: None, open: false });
                }
                self.speak_as(state.bot(&bot), &text)?;
                done()
            }
            "stop_speaking" => {
                platform::hush();
                done()
            }
            "sandbox" => {
                let state = State::load(&state_path())?;
                let bot = arg::<Option<String>>(args, "bot")?;
                let own = match &bot {
                    Some(bot) => state.bot(bot).ok_or("This bot is not in your crew")?.sandbox.clone(),
                    None => None,
                };
                Ok(json!({ "own": own, "all": settings::load().sandbox }))
            }
            "set_sandbox" => {
                let bot: Option<String> = arg(args, "bot")?;
                let yes: Option<bool> = arg(args, "yes")?;
                Ok(json!(self.set_sandbox(bot.as_deref(), arg(args, "sandbox")?, yes.unwrap_or(false))?))
            }
            "test_sandbox" => Ok(serde_json::to_value(self.test_sandbox(&arg::<String>(args, "bot")?)?)?),
            "reset_computer" => self.reset_computer(&arg::<String>(args, "bot")?).and_then(|()| done()),
            "computer" => Ok(serde_json::to_value(self.computer(&arg::<String>(args, "bot")?, arg(args, "picture")?)?)?),
            "control_computer" => self.control_computer(&arg::<String>(args, "bot")?, arg(args, "on")?, "you").and_then(|()| done()),
            "start_lesson" => self.start_lesson(&arg::<String>(args, "bot")?).and_then(|()| done()),
            "end_lesson" => Ok(json!(self.end_lesson(&arg::<String>(args, "bot")?)?)),
            "write_lesson" => Ok(json!(self.write_lesson(&arg::<String>(args, "bot")?, &arg::<String>(args, "steps")?)?)),
            "steer_computer" => self.steer_computer(&arg::<String>(args, "bot")?, &args["step"]).and_then(|()| done()),
            "reset_browser" => self.reset_browser(&arg::<String>(args, "bot")?).and_then(|()| done()),
            "answer_login" => self.answer_login(args).and_then(|()| done()),
            "list_logins" => Ok(json!(browser::saved_logins()?)),
            "forget_login" => browser::forget_login(&arg::<String>(args, "site")?).and_then(|()| done()),
            "usage" => Ok(serde_json::to_value(self.usage())?),
            "run_checks" => Ok(serde_json::to_value(self.run_checks()?)?),
            "preview_import" => {
                let (from, text, agent): (String, String, String) = (arg(args, "from")?, arg(args, "text")?, arg(args, "harness")?);
                Ok(serde_json::to_value(self.preview_import(&from, &text, &agent)?)?)
            }
            "apply_import" => {
                let (from, bots, agent): (String, Vec<ImportBot>, String) = (arg(args, "from")?, arg(args, "bots")?, arg(args, "harness")?);
                Ok(json!(self.apply_import(&from, &bots, &agent)?))
            }
            "share_preview" => Ok(serde_json::to_value(self.share_preview(&arg::<String>(args, "chat")?, arg::<Option<Vec<String>>>(args, "hide")?.as_deref())?)?),
            "share_chat" => {
                let (turns, hide): (Vec<i64>, Option<Vec<String>>) = (arg(args, "turns")?, arg(args, "hide")?);
                self.share_chat(&arg::<String>(args, "chat")?, &turns, arg(args, "tools")?, &hide.unwrap_or_default())
            }
            "build_report" => Ok(serde_json::to_value(self.build_report(&arg::<String>(args, "error")?, &arg::<String>(args, "steps")?)?)?),
            "send_report" => self.send_report(&arg(args, "report")?).and_then(|()| done()),
            "forget_crash" => self.forget_crash().and_then(|()| done()),
            "about" => Ok(serde_json::to_value(About {
                version: self.host.version(),
                data_folder: data_dir().display().to_string(),
                desk: self.host.has_desk(),
            })?),
            "can_type" => Ok(json!(self.host.can_type())),
            "ask_to_type" => {
                self.host.ask_to_type();
                done()
            }
            "pick_screen" => Ok(serde_json::to_value(self.pick_screen()?)?),
            "take_picture" => Ok(serde_json::to_value(self.picture.lock().unwrap().take())?),
            "show_app" => {
                if let Some(page) = arg::<Option<String>>(args, "page")? {
                    self.open_page(page)?;
                    self.changed();
                }
                self.host.show_app();
                done()
            }
            "hide_quick" => {
                self.host.hide_quick();
                done()
            }
            "island_shape" => {
                self.host.island_shape(arg(args, "width")?, arg(args, "height")?);
                done()
            }
            "quit_app" => {
                self.host.quit();
                done()
            }
            _ => Err(format!("Crewdy has no command {cmd}").into()),
        }
    }

    pub(crate) fn changed(&self) {
        self.host.emit(CHANGED, Value::Null);
    }

    /// Puts a status line in place and tells the window to read the new state.
    pub fn show(&self, line: usize, text: String) {
        self.host.line_changed(line, &text);
        self.lines.lock().unwrap()[line] = text;
        self.changed();
    }

    pub(crate) fn change_state(&self, change: impl FnOnce(&mut State) -> Result<()>) -> Result<()> {
        let _files = self.files.lock().unwrap();
        let path = state_path();
        let mut state = State::load(&path)?;
        let page = state.page.clone();
        change(&mut state)?;
        state.save(&path)?;
        if state.page != page {
            self.covered.store(false, Ordering::Relaxed);
        }
        self.changed();
        Ok(())
    }

    /// The old text of a memory does not count any more for one bot or for all. The agents' sessions still know it, so
    /// they start again from the chat. A proposal was never in a session.
    fn memory_left(&self, memory: &Memory, bot: Option<&str>) -> Result<Value> {
        if memory.confirmed {
            history::forget_sessions(&self.db, bot)?;
        }
        self.changed();
        done()
    }

    fn change_bot(&self, id: &str, change: impl FnOnce(&mut Bot)) -> Result<()> {
        self.change_state(|state| {
            change(state.bot_mut(id)?);
            Ok(())
        })
    }

    pub fn view(&self) -> View {
        let state = State::load(&state_path()).unwrap_or_default();
        let (page, approvals) = (self.shown_page(&state), self.approvals.list());
        // The bot and the chat of each thing that waits for the person.
        let mut needs = tasks::needs(&self.db).unwrap_or_default();
        // The bot and the chat of each action or sign-in that a turn waits for.
        let logins = self.logins.list();
        let asks: Vec<(String, String)> = approvals.iter().map(|approval| (approval.bot.clone(), approval.chat.clone()))
            .chain(logins.iter().map(|login| (login.bot.clone(), login.chat.clone()))).collect();
        needs.extend(asks.iter().cloned());
        // The page asks for the view after each change, so the menu bar stays current with it.
        self.host.view_read(&state, needs.len());
        let history = self.shown_history(&page).unwrap_or_else(|error| {
            eprintln!("chat file: {error}");
            HashMap::new()
        });
        let voice = voice_model(&models_dir());
        let suggest = ideas::bots(&self.db).unwrap_or_default();
        View {
            bots: state
                .sidebar_order()
                .into_iter()
                .map(|bot| {
                    let mut view = bot_view(&state, bot);
                    view.suggests = suggest.contains(&view.id);
                    view.needs = needs.iter().filter(|(bot, _)| *bot == view.id).count();
                    let asks = asks.iter().filter(|(bot, _)| *bot == view.id).count();
                    let last = history.get(&view.id).and_then(|turns| turns.last());
                    view.state = bot_state(self.queue.is_working(&view.id), asks, last);
                    view
                })
                .collect(),
            chats: chats::list(&self.db)
                .unwrap_or_default()
                .into_iter()
                .map(|chat| {
                    let asks = asks.iter().filter(|(_, id)| *id == chat.id).count();
                    let last = history.get(&chat.id).and_then(|turns| turns.last());
                    Chat {
                        needs: needs.iter().filter(|(_, id)| *id == chat.id).count(),
                        state: bot_state(self.queue.works_in(&chat.id), asks, last),
                        has_word: state.has_word(&chat.name),
                        ..chat
                    }
                })
                .collect(),
            page,
            colors: mascot::COLORS.map(|(name, hex)| (name.into(), hex.into())).into(),
            harnesses: self.agents(),
            models: Engine::models_installed(&models_dir()),
            models_fetch: self.models_fetch.lock().unwrap().clone(),
            voice: state.knows_voice(voice),
            // An old model must go first, because its recordings go with it.
            sentence: (voice == VOICE_MODEL_SIZE && state.knows_voice(voice)).then(|| SENTENCE.into()),
            sentence_read: !state.sentence.is_empty(),
            lines: self.lines(),
            history,
            listening: self.listening(),
            speaking: self.speaks_in(),
            answering: self.answering.lock().unwrap().clone().filter(|_| self.listening()),
            typing: self.hold.is_on(),
            picture: self.picture.lock().unwrap().is_some(),
            crashed: bugs::crashed(),
            needs: needs.len(),
            away: self.chose_away(),
            back: self.back(),
            approvals,
            logins,
            proposals: memory::list(&self.db, None).unwrap_or_default().into_iter().filter(|memory| !memory.confirmed).collect(),
        }
    }

    /// The newest turns of the open chat, and the last turn of each other chat.
    fn shown_history(&self, page: &str) -> Result<HashMap<String, Vec<Exchange>>> {
        let mut history = history::last_of_each(&self.db)?;
        let open = history::page(&self.db, page, None)?;
        if !open.is_empty() {
            history.insert(page.into(), open);
        }
        Ok(history)
    }

    /// The bot or the chat on screen.
    pub(crate) fn shown_page(&self, state: &State) -> String {
        let chat = state.page.as_deref().filter(|page| chats::get(&self.db, page).is_ok_and(|chat| chat.is_some()));
        chat.map_or_else(|| state.shown_page(), Into::into)
    }

    /// The agents as the last check found them.
    pub(crate) fn agents(&self) -> Vec<Harness> {
        self.harnesses.lock().unwrap().clone()
    }

    pub(crate) fn check_harnesses(&self) -> Vec<Harness> {
        let found = harness::check_all();
        // A new version or another plan can have other models.
        self.agent_models.lock().unwrap().clear();
        self.harnesses.lock().unwrap().clone_from(&found);
        self.changed();
        found
    }

    /// The name people see for the ID of a bot or a chat, which stays the same after a rename.
    pub(crate) fn name_of(&self, id: &str) -> String {
        let bot = State::load(&state_path()).ok().and_then(|state| state.bot(id).map(|bot| bot.name.clone()));
        let chat = || chats::get(&self.db, id).ok().flatten().map(|chat| chat.name);
        bot.or_else(chat).unwrap_or_else(|| id.into())
    }

    /// The ID and the name of the bot or the chat that a wake word belongs to.
    fn owner_of(&self, word: &str) -> (String, String) {
        let bot = State::load(&state_path())
            .ok()
            .and_then(|state| state.bot_for_word(word).map(|bot| (bot.id.clone(), bot.name.clone())));
        let chat = || {
            let chats = chats::list(&self.db).unwrap_or_default();
            chats.into_iter().find(|chat| state::word(&chat.name) == word).map(|chat| (chat.id, chat.name))
        };
        bot.or_else(chat).unwrap_or_else(|| (word.into(), word.into()))
    }

    /// Makes or changes a group or a channel. A new name needs a new wake word.
    fn save_chat(&'static self, wanted: &Chat) -> Result<String> {
        let state = State::load(&state_path())?;
        let old = chats::get(&self.db, &wanted.id)?;
        let id = chats::save(&self.db, &state, wanted)?;
        let saved = chats::get(&self.db, &id)?.ok_or("Crewdy has no such chat")?;
        self.change_state(|state| {
            match &old {
                Some(old) if old.name != saved.name => state.forget_word(&old.name),
                Some(_) => {}
                None => state.page = Some(id.clone()),
            }
            Ok(())
        })?;
        if old.is_none() && saved.kind == "channel" {
            self.open_channel(&id, &saved.bots[0])?;
        }
        Ok(id)
    }

    fn remove_chat(&self, id: &str) -> Result<()> {
        let chat = chats::get(&self.db, id)?.ok_or("Crewdy has no such chat")?;
        self.empty_chat(id)?;
        chats::delete(&self.db, id)?;
        self.change_state(|state| {
            state.forget_word(&chat.name);
            Ok(())
        })
    }

    /// Ends the work in a chat, and deletes its turns.
    fn empty_chat(&self, chat: &str) -> Result<()> {
        self.drop_jobs(|job| side::is_in(&job.chat, chat), "You deleted this chat");
        // A turn that ends now would write in the chat again.
        self.wait_until(|| !self.queue.has(|job| side::is_in(&job.chat, chat)));
        tasks::delete_in(&self.db, chat)?;
        attached::with_copies(&self.db, || history::remove(&self.db, chat))
    }

    /// Ends every turn of a bot. Its agent can still write in the folder of the bot until its turn ends.
    pub(crate) fn end_work(&self, bot: &str, why: &str) {
        self.drop_jobs(|job| job.bot == bot, why);
        self.wait_until(|| !self.queue.is_working(bot) && !self.queue.has(|job| job.bot == bot));
    }

    fn wait_until(&self, done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() && start.elapsed() < STOP_WAIT {
            thread::sleep(STOP_CHECK);
        }
    }

    fn transcript(&self, chat: &str) -> Result<String> {
        Ok(history::transcript(&self.db, chat, |bot| self.name_of(bot))?.ok_or("This chat is empty")?)
    }

    /// Writes a file for the person, and returns its path.
    pub(crate) fn export(&self, name: &str, text: &str) -> Result<Value> {
        let folder = self.host.export_folder();
        std::fs::create_dir_all(&folder)?;
        let path = folder.join(name);
        std::fs::write(&path, text)?;
        only_mine(&path)?;
        Ok(json!(path.display().to_string()))
    }

    /// Changes the agent of a bot. The chat goes on, and the new agent gets what the chat has so far.
    fn set_harness(&self, bot: &str, harness: &str) -> Result<()> {
        let mut old = String::new();
        self.change_state(|state| {
            old = state.bot_mut(bot)?.harness.clone();
            state.set_harness(bot, harness)
        })?;
        if old != harness && !history::page(&self.db, bot, None)?.is_empty() {
            let name = harness::find(harness).map_or(harness, |harness| harness.name());
            history::note(&self.db, bot, bot, &format!("Switched to {name}"))?;
            self.changed();
        }
        Ok(())
    }

    /// The models that an agent offers. The first question starts the agent, and the answer stays until the next check.
    fn list_models(&self, id: &str) -> Result<Vec<Model>> {
        if let Some(models) = self.agent_models.lock().unwrap().get(id) {
            return Ok(models.clone());
        }
        let models = harness::find(id).ok_or("Crewdy does not know this agent")?.models().map_err(|halt| halt.reason())?;
        self.agent_models.lock().unwrap().insert(id.into(), models.clone());
        Ok(models)
    }

    fn set_model(&self, bot: &str, model: &str, effort: &str) -> Result<()> {
        if !harness::is_name(model) || !harness::is_name(effort) {
            return Err("This is not the name of a model".into());
        }
        self.change_bot(bot, |bot| (bot.model, bot.effort) = (model.into(), effort.into()))
    }

    /// A side chat opens beside its main chat, so its main chat is the page.
    fn open_page(&self, bot: String) -> Result<()> {
        let bot = side::main_of(&bot).map_or(bot.clone(), Into::into);
        let _files = self.files.lock().unwrap();
        let path = state_path();
        let mut state = State::load(&path)?;
        match state.bot_mut(&bot) {
            Ok(shown) => shown.unread = false,
            Err(_) => chats::set_unread(&self.db, &bot, false)?,
        }
        state.page = Some(bot);
        state.save(&path)
    }

    pub(crate) fn set_profile(&self, bot: &str, role: &str, instructions: &str) -> Result<()> {
        let role = profile::check_role(role)?;
        self.change_state(|state| {
            let bot = state.bot_mut(bot)?;
            profile::save_instructions(&bot.id, instructions)?;
            bot.role = role;
            Ok(())
        })
    }

    /// The limits of one bot, or of all bots. A bot with none of its own follows the ones for all.
    fn set_sandbox(&self, bot: Option<&str>, wanted: Option<Sandbox>, yes: bool) -> Result<Vec<String>> {
        let wanted = wanted.map(|wanted| sandbox::check(&wanted)).transpose()?;
        let state = State::load(&state_path())?;
        let all = settings::load().sandbox;
        let old = match bot {
            Some(bot) => sandbox::of(state.bot(bot).ok_or("This bot is not in your crew")?),
            None => all.clone(),
        };
        let opened = sandbox::opens(&old, wanted.as_ref().unwrap_or(&all));
        // The window shows these lines, and asks again with a yes.
        if !opened.is_empty() && !yes {
            return Ok(opened);
        }
        match (bot, wanted) {
            (Some(bot), wanted) => self.change_bot(bot, |bot| bot.sandbox = wanted)?,
            (None, Some(wanted)) => {
                let _files = self.files.lock().unwrap();
                settings::save(&Settings { sandbox: wanted, ..settings::load() })?;
                self.changed();
            }
            (None, None) => return Err("Pick the limits first".into()),
        }
        Ok(Vec::new())
    }

    /// Adds a bot with no wake word yet and opens its page. The window then asks the person to teach the wake name.
    pub(crate) fn add_bot(&self, name: &str, harness: &str) -> Result<String> {
        chats::check_free(&self.db, "", name.trim())?;
        let mut id = String::new();
        self.change_state(|state| {
            id = state.add_bot(name, harness)?;
            state.page = Some(id.clone());
            Ok(())
        })?;
        Ok(id)
    }

    /// Makes a bot the primary bot. The old primary bot stays pinned, so it keeps its place near the top.
    fn set_primary(&self, bot: String) -> Result<()> {
        self.change_state(|state| {
            state.bot_mut(&bot)?.hidden = false;
            if let Some(old) = state.primary.replace(bot.clone()).filter(|old| *old != bot)
                && let Ok(old) = state.bot_mut(&old)
            {
                old.pinned = true;
            }
            Ok(())
        })
    }

    /// Deletes a bot: its wake word, avatar, chat, rules, and instructions. The files that it made go too.
    fn delete_bot(&self, bot: &str) -> Result<()> {
        let mut avatar = None;
        self.change_state(|state| {
            if state.primary.as_deref() == Some(bot) {
                return Err("Replace the primary bot before you delete it".into());
            }
            avatar = Some(avatar_path(state, bot)?);
            state.remove_bot(bot).map(drop)
        })?;
        if let Some(avatar) = avatar {
            let _ = std::fs::remove_file(avatar);
        }
        self.end_work(bot, "You deleted this bot");
        self.browsers.close(bot);
        history::remove(&self.db, bot)?;
        for (empty, name) in chats::leave(&self.db, bot)? {
            attached::with_copies(&self.db, || history::remove(&self.db, &empty))?;
            self.change_state(|state| {
                state.forget_word(&name);
                Ok(())
            })?;
        }
        tasks::delete_of(&self.db, bot)?;
        ideas::delete_of(&self.db, bot)?;
        pages::keep_of(&self.db, bot)?;
        approvals::remove_rules_of(&self.db, bot)?;
        self.leave_setup(bot)?;
        memory::delete_of(&self.db, bot)?;
        routines::delete_of(&self.db, bot)?;
        // `bot` was in the state a moment ago, so this is a folder that Crewdy made.
        let folder = bot_dir(bot);
        if folder.exists() {
            std::fs::remove_dir_all(folder)?;
        }
        self.changed();
        Ok(())
    }

    fn set_avatar(&self, bot: &str, png: &str) -> Result<()> {
        use base64::Engine as _;
        let bytes = base64::prelude::BASE64_STANDARD.decode(png)?;
        if !bytes.starts_with(PNG_START) || bytes.len() > IMAGE_LIMIT {
            return Err("Use a PNG image under 2 MB".into());
        }
        let path = avatar_path(&State::load(&state_path())?, bot)?;
        std::fs::create_dir_all(avatars_dir())?;
        std::fs::write(path, &bytes)?;
        self.change_bot(bot, |b| b.avatar = Some(state::now()))
    }

    /// The avatar as a data URL, because the page loads only local images.
    fn avatar(&self, bot: &str) -> Result<String> {
        use base64::Engine as _;
        let bytes = std::fs::read(avatar_path(&State::load(&state_path())?, bot)?)?;
        Ok(format!(
            "data:image/png;base64,{}",
            base64::prelude::BASE64_STANDARD.encode(bytes)
        ))
    }

    /// True when the person can see the open chat now.
    pub(crate) fn sees_page(&self) -> bool {
        !self.covered.load(Ordering::Relaxed) && self.host.page_in_view()
    }

    /// A new message brings a hidden bot back to the sidebar. A reply off screen also marks the bot or the chat unread.
    pub(crate) fn mark_message(&self, bot: &str, reply: bool) {
        let _files = self.files.lock().unwrap();
        let path = state_path();
        let Ok(mut state) = State::load(&path) else {
            return;
        };
        let on_page = state.page.as_deref() == Some(bot) && self.sees_page();
        let Ok(changed) = state.bot_mut(bot) else {
            if reply && !on_page {
                let _ = chats::set_unread(&self.db, bot, true);
            }
            return;
        };
        changed.hidden = false;
        if reply && !on_page {
            changed.unread = true;
        }
        let _ = state.save(&path);
    }

    fn speak_as(&'static self, bot: Option<&Bot>, text: &str) -> std::io::Result<()> {
        let settings = settings::load();
        self.host.speak(
            &spoken_text(text),
            bot.and_then(|b| b.voice.as_deref())
                .or(settings.voice.as_deref()),
            bot.and_then(|b| b.speed).unwrap_or(settings.speed),
            Box::new(|| self.changed()),
        )
    }

    /// The chat whose line sounds now.
    pub(crate) fn speaks_in(&self) -> Option<String> {
        let text = platform::now_speaking()?;
        self.talks.lock().unwrap().find(&text).map(|talk| talk.chat.clone())
    }

    /// A bot says a line aloud in a chat, when the person wants that. The person can answer it with no wake name.
    pub(crate) fn say(&'static self, bot: &Bot, chat: &str, text: &str, approval: Option<&str>) {
        if !settings::load().speak_replies || self.training.lock().unwrap().is_some() {
            return;
        }
        let talk = Talk { chat: chat.into(), text: spoken_text(text), approval: approval.map(Into::into), open: true };
        self.talks.lock().unwrap().add(talk);
        if let Err(error) = self.speak_as(Some(bot), text) {
            self.show(STATUS, error.to_string());
        }
    }

    /// Remembers which chat can be answered now, and tells the window when it changes.
    pub(crate) fn set_answering(&self, chat: Option<&str>) {
        let mut now = self.answering.lock().unwrap();
        if now.as_deref() != chat {
            *now = chat.map(Into::into);
            drop(now);
            self.changed();
        }
    }

    pub(crate) fn show_idle(&self) {
        self.show(STATUS, idle_status(self.listening()));
    }

    /// The bots that a prompt goes to, each with the text that its agent gets.
    fn receivers(&self, chat: &str, text: &str) -> Result<Vec<(String, String)>> {
        let state = State::load(&state_path())?;
        let bots = if state.bot(chat).is_some() {
            vec![chat.to_string()]
        } else {
            chats::targets(&chats::get(&self.db, chat)?.ok_or("This bot is not in your crew")?, &state, text)
        };
        let skills = self.skills_for(text)?;
        bots.into_iter().map(|bot| skills::expand(&skills, &bot, text).map(|text| (bot, text))).collect()
    }

    /// Puts a prompt of the person in the queue of the bot, or of each bot that it names in a group. The answer comes on
    /// another thread, so the caller does not wait.
    fn deliver(&'static self, chat: &str, text: &str, files: &[Waiting]) -> Result<()> {
        self.deliver_from(USER, chat, text, files)
    }

    pub(crate) fn deliver_from(&'static self, origin: &str, chat: &str, text: &str, files: &[Waiting]) -> Result<()> {
        let put = |(bot, prompt): (String, String)| Ok((attached::put(&work_folder(&bot)?, files)?, bot, prompt));
        let receivers = self.receivers(chat, text)?.into_iter().map(put).collect::<Result<Vec<_>>>()?;
        let here = origin != phone::ORIGIN;
        if here {
            self.person_is_here();
        }
        if here && memory::plain(text) == MEMORIES_OK {
            memory::confirm_interview(&self.db, chat)?;
        }
        let count = {
            let _files = self.files.lock().unwrap();
            let path = state_path();
            let mut state = State::load(&path)?;
            let count = state.record_send();
            state.save(&path)?;
            count
        };
        self.mark_message(chat, false);
        chats::set_archived(&self.db, chat, false)?;
        let shown = if text.is_empty() { files.iter().map(|(_, name)| name.as_str()).collect::<Vec<_>>().join(", ") } else { text.into() };
        self.show(PROMPT, format!("{}: {shown}", self.name_of(chat)));
        self.show(WEEK, week_line(count));
        if here {
            self.host.play(Sound::Sent);
        }
        for (attached, bot, prompt) in receivers {
            self.queue_prompt(chat, &bot, text, prompt, origin, &attached)?;
        }
        Ok(())
    }

    /// Asks a question in a side chat of a bot or a group. No `id` starts a new one. Returns the ID. The lead bot of a group
    /// answers, and a skill works as in the main chat.
    fn ask_side(&'static self, chat: &str, id: Option<String>, text: &str) -> Result<String> {
        let text = typed(text)?;
        let id = id.map_or_else(|| side::new_id(chat), Ok)?;
        if side::main_of(&id) != Some(chat) {
            return Err("This side chat belongs to another chat".into());
        }
        let state = State::load(&state_path())?;
        let bot = match state.bot(chat) {
            Some(bot) => bot.id.clone(),
            None => chats::get(&self.db, chat)?.and_then(|chat| chat.bots.first().cloned()).ok_or("This bot is not in your crew")?,
        };
        let prompt = skills::expand(&self.skills_for(&text)?, &bot, &text)?;
        self.queue_prompt(&id, &bot, &text, prompt, side::ORIGIN, &[])?;
        Ok(id)
    }

    /// A prompt typed in the chat, or a choice clicked in it. It goes the same way as a spoken prompt. `drafts` are its
    /// files, and `again` is a turn that had the same prompt, so its files go too.
    fn send_prompt(&'static self, bot: String, text: &str, drafts: &[String], again: Option<i64>) -> Result<()> {
        let text = text.trim().to_string();
        let mut files = self.drafts.get(drafts)?;
        if let Some(turn) = again {
            files.extend(attached::of_old(&history::turn(&self.db, turn)?.1)?);
        }
        if text.is_empty() && files.is_empty() {
            return Err("Type a prompt first".into());
        }
        if text.chars().count() > TYPED_LIMIT {
            return Err(format!("Use {TYPED_LIMIT} characters or fewer").into());
        }
        self.deliver(&bot, &text, &files)
            .inspect_err(|_| self.host.play(Sound::Refused))?;
        self.drafts.forget(drafts);
        Ok(())
    }

    /// The microphone button: the next words go to this bot, with no wake word.
    fn dictate(&self, bot: String, task: bool) -> Result<()> {
        if !self.listening() {
            return Err("Wake names are paused. Click Paused in the top bar to listen again.".into());
        }
        self.task.store(task, Ordering::Relaxed);
        *self.dictate.lock().unwrap() = Some(bot);
        Ok(())
    }

    /// The menu bar item Talk to: the next words go to the primary bot. False when there is no primary bot.
    pub fn talk(&self) -> bool {
        match State::load(&state_path()).ok().and_then(|s| s.primary) {
            Some(bot) if self.listening() => *self.dictate.lock().unwrap() = Some(bot),
            Some(_) => self.show(STATUS, "Wake names paused. Resume Listening first.".into()),
            None => {
                self.show(STATUS, "Choose a primary bot first".into());
                return false;
            }
        }
        true
    }

    pub(crate) fn voices(&self) -> Vec<String> {
        self.voices.get_or_init(|| self.host.voices()).clone()
    }

    /// Saves the voice and speed of a bot, then reads a short line with them.
    fn set_voice(&'static self, bot: &str, voice: Option<String>, speed: f32) -> Result<()> {
        if voice.as_ref().is_some_and(|v| !self.voices().contains(v)) {
            return Err("This voice is not on this computer".into());
        }
        if !settings::SPEEDS.contains(&speed) {
            return Err("Use a speed from 0.5x to 2x".into());
        }
        let mut name = String::new();
        self.change_bot(bot, |b| {
            b.voice = voice.clone();
            b.speed = Some(speed);
            name = b.name.clone();
        })?;
        Ok(self.host.speak(&format!("Hi, I am {name}."), voice.as_deref(), speed, Box::new(|| self.changed()))?)
    }

    /// Saves the settings and puts each one in force at once.
    pub fn set_settings(&'static self, wanted: Settings) -> Result<()> {
        if wanted.voice.as_ref().is_some_and(|v| !self.voices().contains(v)) {
            return Err("This voice is not on this computer".into());
        }
        let (old, settings) = {
            let _files = self.files.lock().unwrap();
            let old = settings::load();
            let settings = settings::from_window(wanted, &old);
            settings::save(&settings)?;
            (old, settings)
        };
        if old.launch_at_login != settings.launch_at_login {
            self.host.set_launch_at_login(settings.launch_at_login)?;
        }
        self.apply_settings(&settings);
        if old.listening != settings.listening {
            self.show(STATUS, idle_status(settings.listening));
        }
        if (old.voice.as_ref(), old.speed) != (settings.voice.as_ref(), settings.speed) {
            self.host.speak("This is my voice.", settings.voice.as_deref(), settings.speed, Box::new(|| self.changed()))?;
        }
        Ok(())
    }

    pub fn apply_settings(&self, settings: &Settings) {
        self.listening.store(settings.listening, Ordering::Relaxed);
        self.host.settings_changed(settings);
    }

    /// The menu bar item that pauses or resumes listening.
    pub fn toggle_listening(&'static self) -> Result<()> {
        let mut settings = settings::load();
        settings.listening = !settings.listening;
        self.set_settings(settings)?;
        self.changed();
        Ok(())
    }

    /// A link in a bot reply. Only a web link opens, so a reply cannot start a file or an app.
    fn open_url(&self, url: &str) -> Result<()> {
        let web = url.starts_with("https://") || url.starts_with("http://");
        if !web || url.len() > 2048 || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("Crewdy opens only web links".into());
        }
        Ok(self.host.open(url)?)
    }

    /// Runs what the microphone heard. `answer` is the spoken line that the person answers with no wake name.
    fn handle(&'static self, event: Event, answer: Option<&Talk>) {
        match event {
            Event::Woke(word) => {
                if settings::load().wake_sound {
                    self.host.play(Sound::Wake);
                }
                self.show(STATUS, format!("Listening for {}", self.owner_of(&word).1));
            }
            Event::Prompt { bot: word, text, voice } => {
                if let Some(answer) = answer {
                    return self.answered(answer, &text, voice);
                }
                let (bot, name) = self.owner_of(&word);
                let mut text = sentence(&text);
                if self.task.swap(false, Ordering::Relaxed) && !text.is_empty() {
                    text = format!("{TASK_PROMPT}{text}");
                }
                let refused = if voice < VOICE_MATCH {
                    Some(format!("Voice not matched ({voice:.2})"))
                } else if text.is_empty() {
                    Some("No prompt heard".to_string())
                } else if text.to_lowercase().ends_with("cancel") {
                    Some("Cancelled".to_string())
                } else {
                    None
                };
                if let Some(reason) = refused {
                    self.host.play(Sound::Refused);
                    self.show(PROMPT, format!("{name}: {text}"));
                    self.show(STATUS, reason);
                    return;
                }
                let waiting: Vec<_> = self.approvals.list().into_iter().filter(|approval| approval.chat == bot).collect();
                let result = match waiting.as_slice() {
                    [approval] if talk::decision(&text).is_some() => self.decide_aloud(approval, &text, true),
                    _ => self.deliver(&bot, &text, &[]),
                };
                if let Err(error) = result {
                    self.host.play(Sound::Refused);
                    self.show(STATUS, error.to_string());
                }
            }
        }
    }

    /// A spoken decision. `sure` says that the voice is the person's own. Without it only "refuse" counts.
    fn decide_aloud(&self, approval: &Approval, text: &str, sure: bool) -> Result<()> {
        match talk::decision(text) {
            // Speech that is near can say "allow", so an action that matters, or one with a file to look at, needs a click.
            Some("once") if approval.sensitive.is_some() || approval.has_file => Err("Click to allow this one".into()),
            Some("once") if !sure => Err(format!("Say {}, allow it. Or click.", self.name_of(&approval.chat)).into()),
            Some(decision) => {
                self.approvals.decide(&approval.id, decision, false, None)?;
                self.host.play(Sound::Sent);
                self.changed();
                Ok(())
            }
            None => Err("Say allow or refuse, or click".into()),
        }
    }

    /// An answer to a spoken line, with no wake name. Any voice that is near can speak in this time, so only the person's own
    /// voice sends a prompt. Another voice can only end the talk or refuse.
    fn answered(&'static self, line: &Talk, text: &str, voice: f32) {
        let text = sentence(text);
        if text.is_empty() || talk::is_ending(&text) || text.to_lowercase().ends_with("cancel") {
            self.host.play(Sound::Closed);
            return self.show_idle();
        }
        let waiting = line.approval.as_ref().and_then(|id| self.approvals.list().into_iter().find(|a| a.id == *id));
        let words = State::load(&state_path()).map(|state| state.words).unwrap_or_default();
        let called = talk::called(&text, words.into_iter().map(|word| word.name)).filter(|(_, rest)| !rest.is_empty());
        let (chat, said) = called.map_or_else(|| (line.chat.clone(), text.clone()), |(word, rest)| (self.owner_of(&word).0, sentence(rest)));
        let result = match waiting.filter(|approval| approval.chat == chat) {
            Some(approval) => self.decide_aloud(&approval, &said, said != text && voice >= VOICE_MATCH),
            None if voice < ANSWER_MATCH => Err(format!("Crewdy did not know this voice. Say {} first, then your answer.", self.name_of(&chat)).into()),
            None => self.deliver(&chat, &said, &[]),
        };
        if let Err(error) = result {
            self.host.play(Sound::Refused);
            self.show(PROMPT, format!("{}: {said}", self.name_of(&chat)));
            self.show(STATUS, error.to_string());
        }
    }

    /// The microphone is open only while Crewdy listens for wake names, records a wake name, or hears a text to type.
    fn needs_mic(&self) -> bool {
        self.listening() || self.hold.is_on() || self.training.lock().unwrap().is_some()
    }

    /// Listens with the speech models of the desktop app. It waits for them, and returns only on an error.
    pub fn listen(&'static self) -> Result<()> {
        if !Engine::models_installed(&models_dir()) {
            self.show(STATUS, "Get the speech models in the Setup checklist".into());
            while !Engine::models_installed(&models_dir()) {
                thread::sleep(MODELS_CHECK);
            }
        }
        let rate = platform::mic_rate()?;
        let _ = self.rate.set(rate);
        loop {
            self.hear_with(&Engine::load(&models_dir())?, rate)?;
        }
    }

    /// The microphone loop. It returns when the voice model on the disk is another one than in `engine`.
    fn hear_with(&'static self, engine: &Engine, rate: i32) -> Result<()> {
        let mut listener = Listener::new(engine, rate)?;
        let (mut known, mut last_check) = (None, Instant::now() - Duration::from_secs(2));
        let (mut talk, mut answer) = (Conversation::default(), None::<Talk>);
        let mut held = Held::default();
        self.show(STATUS, idle_status(self.listening()));
        loop {
            // While paused, the stream is closed, so macOS shows no microphone in use.
            if !self.needs_mic() {
                thread::sleep(MIC_IDLE);
                continue;
            }
            let (stream, mic, _) = platform::open_mic()?;
            while self.needs_mic() {
                let samples = match mic.recv_timeout(MIC_IDLE) {
                    Ok(samples) => samples,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => return Err("microphone stopped".into()),
                };
                if let Some(training) = self.training.lock().unwrap().as_ref() {
                    let _ = training.send(samples);
                    continue;
                }
                if self.hold.is_on() {
                    held.add(&samples, rate);
                    continue;
                }
                if held.has_sound() {
                    held.add(&samples, rate);
                    self.end_held(&mut held, engine, rate, &mic);
                    continue;
                }
                if !self.listening() {
                    continue;
                }
                if !listener.is_listening() && last_check.elapsed() >= Duration::from_secs(1) {
                    last_check = Instant::now();
                    if voice_model(&models_dir()) != engine.voice_model {
                        return Ok(());
                    }
                    let state = State::load(&state_path())?;
                    let profile = (state.voice_print(engine.voice_model), state.words);
                    if known.as_ref() != Some(&profile) {
                        listener.set_profile(&profile.1, profile.0.clone())?;
                        known = Some(profile);
                    }
                }
                if let Some(id) = self.dictate.lock().unwrap().take() {
                    let name = self.name_of(&id);
                    platform::hush();
                    answer = None;
                    self.set_answering(None);
                    listener.start(&state::word(&name), 0.0);
                    self.show(STATUS, format!("Listening for {name}"));
                }
                // A reply read aloud can say a bot name, and that must not wake the bot.
                if !listener.is_listening() {
                    match self.follow(&mut talk, &mut listener, &samples, rate) {
                        Next::Listen => {}
                        Next::Ignore => continue,
                        Next::Start(line) => {
                            answer = Some(line);
                            continue;
                        }
                    }
                }
                if let Some(event) = listener.push(&samples)? {
                    if matches!(event, Event::Woke(_)) {
                        (talk, answer) = (Conversation::default(), None);
                        self.set_answering(None);
                    }
                    self.handle(event, answer.as_ref());
                }
            }
            self.end_held(&mut held, engine, rate, &mic);
            drop(stream);
        }
    }

    /// Records from the live microphone, with a tone before each take. No bot speaks in that time, because its voice would get
    /// in the print. `stop_teaching` ends it.
    fn record(&self, takes: usize, seconds: usize, rate: i32) -> Result<Vec<Vec<f32>>> {
        let (sender, mic) = channel();
        *self.training.lock().unwrap() = Some(sender);
        platform::hush();
        let audio = (1..=takes).map(|take| {
            self.host.emit(TRAINING, json!(take));
            self.host.play(Sound::Take);
            while mic.try_recv().is_ok() {}
            let mut audio = Vec::new();
            while audio.len() < rate as usize * seconds {
                audio.extend(mic.recv().map_err(|_| "Cancelled")?);
            }
            Ok(audio)
        });
        let audio = audio.collect::<Result<Vec<_>>>();
        *self.training.lock().unwrap() = None;
        let audio = audio?;
        self.host.emit(TRAINING, json!(takes + 1));
        Ok(audio)
    }

    /// Records one sentence for the voice print. It is about the person, so one is enough for all bots.
    fn record_sentence(&self) -> Result<()> {
        let rate = *self.rate.get().ok_or("The microphone is not ready")?;
        let engine = Engine::load(&models_dir())?;
        let print = engine.read_sentence(rate, &self.record(1, SENTENCE_SECONDS, rate)?.concat())?;
        self.change_state(|state| state.set_sentence(print, engine.voice_model))
    }

    /// Records the name 5 times, then makes it the name and the wake word of the bot or the chat.
    fn teach(&self, id: &str, name: &str) -> Result<String> {
        let state = State::load(&state_path())?;
        let name = state.check_name(id, name)?;
        chats::check_free(&self.db, id, &name)?;
        let rate = *self.rate.get().ok_or("The microphone is not ready")?;
        let engine = Engine::load(&models_dir())?;
        let takes = self.record(TAKES, TAKE_SECONDS, rate)?;
        let word = engine.enroll(&name, &takes, rate)?;
        let voice = engine.embedding(rate, &takes.concat())?;
        let chat = chats::get(&self.db, id)?;
        self.change_state(|state| {
            let Some(chat) = &chat else {
                return state.rename(id, &name, word, voice, engine.voice_model);
            };
            chats::rename(&self.db, id, &name)?;
            state.forget_word(&chat.name);
            state.add_word(word, voice, engine.voice_model);
            Ok(())
        })?;
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_bar_lines_read_well() {
        assert_eq!(
            [week_line(0), week_line(1), week_line(3)],
            [
                "No prompts this week",
                "1 prompt this week",
                "3 prompts this week"
            ]
        );
        let mut state = State::default();
        assert_eq!(talk_label(&state), "Choose a Primary Bot…");
        let id = state.add_bot("Nova", harness::DEFAULT).unwrap();
        state.primary = Some(id);
        assert_eq!(talk_label(&state), "Talk to Nova");
    }

    #[test]
    fn a_bot_view_names_its_harness_and_wake_word() {
        let mut state = State::default();
        let id = state.add_bot("Nova", harness::DEFAULT).unwrap();
        let view = bot_view(&state, state.bot(&id).unwrap());
        assert_eq!((view.harness_name.as_str(), view.has_word), ("Test agent", false));
        assert_eq!(view.name_problem, None);
    }

    #[test]
    fn an_approval_shows_before_the_work_and_an_interrupt_stays() {
        let stopped = Exchange { status: "interrupted".into(), ..Exchange::default() };
        assert_eq!(bot_state(true, 1, None), "waiting");
        assert_eq!(bot_state(true, 0, Some(&stopped)), "working");
        assert_eq!(bot_state(false, 0, Some(&stopped)), "interrupted");
        assert_eq!(bot_state(false, 0, None), "idle");
        assert_eq!(file_name("../No va", ".md"), "Crewdy No va.md");
    }

    #[test]
    fn only_a_known_bot_has_an_avatar_path() {
        let mut state = State::default();
        let id = state.add_bot("Nova", harness::DEFAULT).unwrap();
        assert_eq!(avatar_path(&state, &id).unwrap(), avatars_dir().join(format!("{id}.png")));
        for id in ["../state", "../../x", "/tmp/x", "bot-unknown", ""] {
            assert!(avatar_path(&state, id).is_err(), "{id}");
        }
    }

    #[test]
    fn a_missing_argument_reads_as_none() {
        let args = json!({ "bot": "bot-1" });
        assert_eq!(arg::<String>(&args, "bot").unwrap(), "bot-1");
        assert_eq!(arg::<Option<bool>>(&args, "task").unwrap(), None);
        assert!(arg::<String>(&args, "text").is_err());
    }
}
