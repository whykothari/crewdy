use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crewdy::account::{self, BotRow, Session};
use crewdy::bridge::{self, GROK_HOST, HOSTS, Hub, Intro};
use crewdy::platform::{self, Sound};
use crewdy::settings::Settings;
use crewdy::setup::{self, Assistant, Setup};
use crewdy::speech::{Engine, Event, Listener, VOICE_MATCH};
use crewdy::state::{self, Bot, State};
use crewdy::{Result, data_dir};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_clipboard_manager::ClipboardExt;

const STATUS: usize = 0;
/// How often a paused Crewdy checks whether it must open the microphone again.
const MIC_IDLE: Duration = Duration::from_millis(200);
/// The room still echoes Crewdy's voice for a moment after it stops reading aloud.
const OWN_VOICE_TAIL: Duration = Duration::from_millis(500);
const PROMPT: usize = 1;
const REPLY: usize = 2;
const WEEK: usize = 3;
const TAKES: usize = 5;
/// A take starts at the tone, so it leaves time to react before the name.
const TAKE_SECONDS: usize = 3;
const VOICE_SECONDS: usize = 8;
const VOICE_SENTENCE: &str = "The quick brown fox jumps over the lazy dog, and then the team reviews the plan for next week.";
const MENU_TEXT_LIMIT: usize = 90;
const SPOKEN_TEXT_LIMIT: usize = 600;
const HISTORY_LIMIT: usize = 200;
// Room for a typed prompt and the text files attached to it.
const TYPED_LIMIT: usize = 20_000;
/// Teach a task: the spoken steps go to the bot with this request in front.
const TASK_PROMPT: &str = "Learn this task. When I ask for it by name later, do it the same way, \
    and ask me about any step that is not clear. The task: ";
/// The first prompt to a new bot. Crewdy does not show it, so the chat starts with the bot's own hello.
const INTRO_PROMPT: &str = "Crewdy intro: say hello to the person who added you to Crewdy. \
    In two or three short sentences, say your name and what work you can take off their plate. \
    Then ask what they want you focused on first, and give 4 short answers in choices.";
const SPEEDS: std::ops::RangeInclusive<f32> = 0.5..=2.0;
const IMAGE_LIMIT: usize = 2 * 1024 * 1024;
const PNG_START: &[u8] = b"\x89PNG\r\n\x1a\n";
const WINDOW: &str = "main";
const TRAY: &str = "main";
const SYNC_EVERY: Duration = Duration::from_secs(20);
/// Support links. Replace them when the Crewdy site is live.
const LINKS: [(&str, &str); 3] = [
    ("help", "https://crewdy.example/help"),
    (
        "feedback",
        "mailto:feedback@example.com?subject=Crewdy%20feedback",
    ),
    ("privacy", "https://crewdy.example/privacy"),
];

struct Bridge {
    hub: Arc<Hub>,
    /// None when you run your own tunnel.
    tunnel: Mutex<Option<Child>>,
}

/// One prompt and its answer. All show in the chat and in Activity.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Exchange {
    time: u64,
    prompt: String,
    answer: String,
    #[serde(default)]
    choices: Vec<String>,
    /// When the answer came. The chat shows how long the bot took.
    #[serde(default)]
    answered: u64,
}

#[derive(Default)]
struct Shared {
    bridge: OnceLock<Bridge>,
    setup_url: OnceLock<String>,
    lines: Mutex<[String; 4]>,
    /// The exchanges of each bot, oldest first. They stay in history.json across restarts.
    history: Mutex<HashMap<String, Vec<Exchange>>>,
    voices: OnceLock<Vec<String>>,
    /// While a wake name is taught, the microphone audio goes here and not to the wake word model.
    training: Mutex<Option<std::sync::mpsc::Sender<Vec<f32>>>>,
    rate: OnceLock<i32>,
    /// Bots that signed in and said their name, but are not imported yet.
    pending: Mutex<Vec<Pending>>,
    /// False while the person pauses listening in Settings.
    listening: AtomicBool,
    /// A bot whose next prompt the person starts with the microphone button, with no wake word.
    dictate: Mutex<Option<String>>,
    /// The next spoken prompt is a task to learn, from Teach a task.
    task: AtomicBool,
    /// The bot list that the database has, so Crewdy sends only a changed list.
    synced: Mutex<Option<Vec<BotRow>>>,
}

struct Pending {
    bot: String,
    host: String,
    name: String,
    picture: Option<Vec<u8>>,
}

/// A bot that waits in the Sync sheet for the person to import it.
#[derive(Serialize)]
struct PendingView {
    bot: String,
    host: String,
    name: String,
    picture: Option<String>,
    problem: Option<String>,
}

struct MenuLines([MenuItem<tauri::Wry>; 4]);

/// The menu bar item that pauses or resumes listening. Its text follows the setting.
struct ListenItem(MenuItem<tauri::Wry>);

fn listen_label(listening: bool) -> &'static str {
    if listening {
        "Pause Listening"
    } else {
        "Resume Listening"
    }
}

/// The status line when no prompt waits. It says whether Crewdy hears wake names.
fn idle_status(listening: bool) -> String {
    (if listening {
        "Listening for wake names"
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

/// The menu bar item that talks to the primary bot. It names the bot, so the person knows who hears them.
struct TalkItem(MenuItem<tauri::Wry>);

fn talk_label(state: &State) -> String {
    state
        .primary
        .as_deref()
        .and_then(|id| state.bot(id))
        .map_or_else(
            || "Choose a Primary Bot…".into(),
            |bot| format!("Talk to {}", bot.shown_name()),
        )
}

#[derive(Serialize)]
struct View {
    setup: Setup,
    page: String,
    hosts: [&'static str; 2],
    lines: [String; 4],
    history: HashMap<String, Vec<Exchange>>,
    pending: Vec<PendingView>,
    listening: bool,
}

fn state_path() -> PathBuf {
    data_dir().join("state.json")
}

fn history_path() -> PathBuf {
    data_dir().join("history.json")
}

fn load_history() -> HashMap<String, Vec<Exchange>> {
    std::fs::read(history_path())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save_history(history: &HashMap<String, Vec<Exchange>>) {
    if let Ok(bytes) = serde_json::to_vec(history) {
        let _ = std::fs::write(history_path(), bytes);
    }
}

fn open_mic() -> Result<(cpal::Stream, Receiver<Vec<f32>>, i32)> {
    let device = cpal::default_host()
        .default_input_device()
        .ok_or("no microphone")?;
    let config = device.default_input_config()?;
    let (rate, channels) = (config.sample_rate() as i32, config.channels() as usize);
    let (sender, receiver) = channel();
    let stream = device.build_input_stream(
        config.into(),
        move |data: &[f32], _: &_| {
            let _ = sender.send(
                data.chunks(channels)
                    .map(|f| f.iter().sum::<f32>() / channels as f32)
                    .collect(),
            );
        },
        |error| eprintln!("microphone: {error}"),
        None,
    )?;
    stream.play()?;
    Ok((stream, receiver, rate))
}

fn add_word(name: &str) -> Result<()> {
    let engine = Engine::load(&data_dir().join("models"))?;
    let (_stream, mic, rate) = open_mic()?;
    let mut takes = Vec::new();
    for take in 1..=TAKES {
        println!("Say \"{name}\" now ({take}/{TAKES})");
        platform::play(Sound::Take);
        while mic.try_recv().is_ok() {}
        let mut audio = Vec::new();
        while audio.len() < rate as usize * TAKE_SECONDS {
            audio.extend(mic.recv()?);
        }
        takes.push(audio);
    }
    let word = engine.enroll(name, &takes, rate)?;
    let mut state = State::load(&state_path())?;
    let mut voice_audio = takes.concat();
    if state.voice.is_empty() {
        println!("Read this aloud: {VOICE_SENTENCE}");
        platform::play(Sound::Take);
        while voice_audio.len() < takes.concat().len() + rate as usize * VOICE_SECONDS {
            voice_audio.extend(mic.recv()?);
        }
    }
    let voice = engine.embedding(rate, &voice_audio)?;
    println!("{} is live, with limit {}", word.name, word.threshold);
    state.add_word(word, voice);
    state.save(&state_path())
}

fn sentence(text: &str) -> String {
    let lower = text.to_lowercase();
    let mut chars = lower.chars();
    chars.next().map_or(String::new(), |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// Puts a line in the menu and tells the window to read the new state.
fn show(app: &AppHandle, line: usize, text: String) {
    let short: String = text.chars().take(MENU_TEXT_LIMIT).collect();
    if let Some(lines) = app.try_state::<MenuLines>() {
        let _ = lines.0[line].set_text(&short);
    }
    app.state::<Shared>().lines.lock().unwrap()[line] = text;
    let _ = app.emit("changed", ());
}

fn remember_prompt(app: &AppHandle, bot: &str, prompt: &str) {
    let shared = app.state::<Shared>();
    let mut history = shared.history.lock().unwrap();
    let exchanges = history.entry(bot.to_string()).or_default();
    exchanges.push(Exchange {
        time: state::now(),
        prompt: prompt.into(),
        ..Exchange::default()
    });
    let extra = exchanges.len().saturating_sub(HISTORY_LIMIT);
    exchanges.drain(..extra);
    save_history(&history);
    drop(history);
    mark_message(app, bot, false);
    let _ = app.emit("changed", ());
}

/// The answer goes with the last prompt that has none, else it stands alone.
fn remember_answer(app: &AppHandle, bot: &str, answer: &str, choices: Vec<String>) {
    let shared = app.state::<Shared>();
    let mut history = shared.history.lock().unwrap();
    let exchanges = history.entry(bot.to_string()).or_default();
    match exchanges.last_mut() {
        Some(last) if last.answer.is_empty() && !last.prompt.is_empty() => {
            last.answer = answer.into();
            last.choices = choices;
            last.answered = state::now();
        }
        _ => exchanges.push(Exchange {
            time: state::now(),
            answer: answer.into(),
            choices,
            answered: state::now(),
            ..Exchange::default()
        }),
    }
    save_history(&history);
    drop(history);
    mark_message(app, bot, true);
}

fn deliver(bot: String, text: String, app: &AppHandle) -> Result<()> {
    app.state::<Shared>()
        .bridge
        .get()
        .ok_or("The bridge is not ready")?
        .hub
        .ask(&bot, &text)?;
    let path = state_path();
    let mut state = State::load(&path)?;
    let count = state.record_send();
    state.save(&path)?;
    show(app, WEEK, week_line(count));
    platform::play(Sound::Sent);
    show(app, STATUS, format!("Waiting for {}", bot_name(&bot)));
    Ok(())
}

/// The name people see for a bot ID, which stays the same after a rename.
fn bot_name(id: &str) -> String {
    State::load(&state_path())
        .ok()
        .and_then(|state| state.bot(id).map(|bot| bot.shown_name().to_string()))
        .unwrap_or_else(|| id.to_string())
}

/// The fixed ID and the name of the bot that a wake word belongs to.
fn bot_for_word(word: &str) -> (String, String) {
    State::load(&state_path())
        .ok()
        .and_then(|state| {
            state
                .bot_for_word(word)
                .map(|bot| (bot.id.clone(), bot.shown_name().to_string()))
        })
        .unwrap_or_else(|| (word.to_string(), word.to_string()))
}

fn handle(event: Event, app: &AppHandle) {
    match event {
        Event::Woke(word) => {
            if Settings::load().wake_sound {
                platform::play(Sound::Wake);
            }
            show(
                app,
                STATUS,
                format!("Listening for {}", bot_for_word(&word).1),
            );
        }
        Event::Prompt {
            bot: word,
            text,
            voice,
        } => {
            let (bot, name) = bot_for_word(&word);
            let mut text = sentence(&text);
            if app.state::<Shared>().task.swap(false, Ordering::Relaxed) && !text.is_empty() {
                text = format!("{TASK_PROMPT}{text}");
            }
            remember_prompt(app, &bot, &text);
            show(app, PROMPT, format!("{name}: {text}"));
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
                platform::play(Sound::Refused);
                show(app, STATUS, reason);
                return;
            }
            let app = app.clone();
            thread::spawn(move || {
                if let Err(error) = deliver(bot, text, &app) {
                    platform::play(Sound::Refused);
                    show(&app, STATUS, error.to_string());
                }
            });
        }
    }
}

/// The microphone is open only while Crewdy listens for wake names or records a wake name.
fn needs_mic(app: &AppHandle) -> bool {
    let shared = app.state::<Shared>();
    shared.listening.load(Ordering::Relaxed) || shared.training.lock().unwrap().is_some()
}

/// The input rate, read from the device settings without opening the microphone.
fn mic_rate() -> Result<i32> {
    let device = cpal::default_host()
        .default_input_device()
        .ok_or("no microphone")?;
    Ok(device.default_input_config()?.sample_rate() as i32)
}

fn listen(app: &AppHandle) -> Result<()> {
    let engine = Engine::load(&data_dir().join("models"))?;
    let rate = mic_rate()?;
    let _ = app.state::<Shared>().rate.set(rate);
    let mut listener = Listener::new(&engine, rate)?;
    let (mut words, mut last_check) = (None, Instant::now() - Duration::from_secs(2));
    let mut own_voice = Instant::now() - OWN_VOICE_TAIL;
    let paused = !app.state::<Shared>().listening.load(Ordering::Relaxed);
    show(app, STATUS, idle_status(!paused));
    loop {
        // While paused, the stream is closed, so macOS shows no microphone in use.
        if !needs_mic(app) {
            std::thread::sleep(MIC_IDLE);
            continue;
        }
        let (stream, mic, _) = open_mic()?;
        while needs_mic(app) {
            let samples = match mic.recv_timeout(MIC_IDLE) {
                Ok(samples) => samples,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Err("microphone stopped".into()),
            };
            if let Some(training) = app.state::<Shared>().training.lock().unwrap().as_ref() {
                let _ = training.send(samples);
                continue;
            }
            if !app.state::<Shared>().listening.load(Ordering::Relaxed) {
                continue;
            }
            if !listener.is_listening() && last_check.elapsed() >= Duration::from_secs(1) {
                last_check = Instant::now();
                let state = State::load(&state_path())?;
                if words.as_ref() != Some(&state.words) {
                    listener.set_profile(&state.words, state.voice)?;
                    words = Some(state.words);
                }
            }
            if let Some(bot) = app.state::<Shared>().dictate.lock().unwrap().take() {
                let state = State::load(&state_path())?;
                if let Some(bot) = state.bot(&bot) {
                    listener.start(&bot.word());
                    show(app, STATUS, format!("Listening for {}", bot.shown_name()));
                }
            }
            // A reply read aloud can say a bot name, and that must not wake the bot.
            if !listener.is_listening() {
                if platform::is_speaking() {
                    own_voice = Instant::now();
                }
                if own_voice.elapsed() < OWN_VOICE_TAIL {
                    listener.forget();
                    continue;
                }
            }
            if let Some(event) = listener.push(&samples)? {
                handle(event, app);
            }
        }
        drop(stream);
    }
}

/// Each Grok bot has its own routine. Its secrets are named after the bot ID, such as crewdy-grok-url.
fn routine(bot: &str) -> Option<(String, String)> {
    let id = bot.to_lowercase();
    Some((
        platform::secret(&format!("crewdy-{id}-url"))?,
        platform::secret(&format!("crewdy-{id}-key"))?,
    ))
}

fn host_icon_path(id: &str) -> PathBuf {
    data_dir().join("host-icons").join(id)
}

fn save_host_icon(id: &str, bytes: &[u8]) -> Result<()> {
    let path = host_icon_path(id);
    std::fs::create_dir_all(path.parent().ok_or("no host icon folder")?)?;
    Ok(std::fs::write(path, bytes)?)
}

fn data_url(bytes: &[u8]) -> Option<String> {
    use base64::Engine as _;
    let kind = bridge::picture_type(bytes)?;
    Some(format!(
        "data:{kind};base64,{}",
        base64::prelude::BASE64_STANDARD.encode(bytes)
    ))
}

/// A known bot gets its new host name and picture. A new bot waits in the Sync sheet.
fn introduced(app: &AppHandle, hub: &Hub, intro: Intro) -> Result<()> {
    let picture = intro
        .picture
        .as_deref()
        .and_then(|url| hub.fetch_picture(url));
    let path = state_path();
    let mut state = State::load(&path)?;
    if state.bot(&intro.bot).is_some() {
        state.set_host_name(&intro.bot, &intro.name)?;
        if let Some(bytes) = picture {
            save_host_icon(&intro.bot, &bytes)?;
            state.bot_mut(&intro.bot)?.icon = Some(state::now());
        }
        state.save(&path)?;
    } else {
        let Some(host) = intro.host else {
            return Ok(());
        };
        let shared = app.state::<Shared>();
        let mut pending = shared.pending.lock().unwrap();
        // A bot that answers the same prompt twice shows once.
        pending.retain(|p| p.bot != intro.bot && (p.host != host || p.name != intro.name));
        pending.push(Pending {
            bot: intro.bot,
            host,
            name: intro.name,
            picture,
        });
    }
    let _ = app.emit("changed", ());
    Ok(())
}

/// A tunnel address in settings gives a fixed address on port 47830. With a token in the secret store, Crewdy runs a
/// named Cloudflare tunnel. Without one, you run your own tunnel, such as Tailscale Funnel. With no address, a
/// temporary tunnel gives a new address on each start.
fn open_bridge() -> Result<(TcpListener, Option<Child>, String)> {
    if let Some(address) = Settings::load().tunnel_url {
        let address = bridge::tunnel_address(&address)?;
        let listener = TcpListener::bind(("127.0.0.1", bridge::TUNNEL_PORT))
            .map_err(|error| format!("Port {} is in use: {error}", bridge::TUNNEL_PORT))?;
        let tunnel = match platform::secret("crewdy-tunnel-token") {
            Some(token) => Some(bridge::open_named_tunnel(&token)?),
            None => None,
        };
        return Ok((listener, tunnel, address));
    }
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let (tunnel, address) = bridge::open_tunnel(listener.local_addr()?.port())?;
    Ok((listener, Some(tunnel), address))
}

fn start_bridge(app: &AppHandle) -> Result<()> {
    let (listener, tunnel, address) = open_bridge()?;
    let (sender, replies) = channel();
    let (introduce, intros) = channel();
    let hub = Hub::new(address, sender, introduce, Box::new(routine));
    // A temporary tunnel gets a new address on each start, and that ends every sign-in anyway.
    let hub = Arc::new(match Settings::load().tunnel_url {
        Some(_) => hub.keep_in(data_dir().join("bridge.json")),
        None => hub,
    });
    let served = hub.clone();
    let (intro_app, intro_hub) = (app.clone(), hub.clone());
    thread::spawn(move || {
        for intro in intros {
            if let Err(error) = introduced(&intro_app, &intro_hub, intro) {
                show(&intro_app, STATUS, error.to_string());
            }
        }
    });
    app.state::<Shared>()
        .bridge
        .set(Bridge {
            hub,
            tunnel: Mutex::new(tunnel),
        })
        .map_err(|_| "the bridge started twice")?;
    let log = Some(data_dir().join("requests.log"));
    thread::spawn(move || bridge::serve(listener, served, log));
    for reply in replies {
        remember_answer(app, &reply.bot, &reply.text, reply.choices);
        show(
            app,
            REPLY,
            format!("{}: {}", bot_name(&reply.bot), reply.text),
        );
        show(
            app,
            STATUS,
            idle_status(app.state::<Shared>().listening.load(Ordering::Relaxed)),
        );
        let spoken: String = reply.text.chars().take(SPOKEN_TEXT_LIMIT).collect();
        let settings = Settings::load();
        if !settings.speak_replies {
            continue;
        }
        let state = State::load(&state_path())?;
        let bot = state.bot(&reply.bot);
        platform::speak(
            &spoken,
            bot.and_then(|b| b.voice.as_deref())
                .or(settings.voice.as_deref()),
            bot.and_then(|b| b.speed).unwrap_or(settings.speed),
        )?;
    }
    Ok(())
}

fn snapshot(shared: &Shared, state: &State) -> Setup {
    let hub = shared.bridge.get().map(|bridge| &bridge.hub);
    let assistants = state
        .sidebar_order()
        .into_iter()
        .map(|bot| {
            let (signed_in, subscribed) = hub.map_or((false, false), |hub| hub.connection(&bot.id));
            Assistant {
                name: bot.service.clone(),
                bot: bot.id.clone(),
                word: bot.shown_name().into(),
                host_name: bot.name.clone(),
                icon: bot.icon,
                voice: bot.voice.clone(),
                speed: bot.speed.unwrap_or(1.0),
                name_problem: state
                    .check_name(&bot.id, bot.shown_name())
                    .err()
                    .map(|e| e.to_string()),
                alias_name: bot.alias_name.clone(),
                alias_icon: bot.alias_icon,
                has_word: state.words.iter().any(|w| w.name == bot.word()),
                signed_in,
                wake_ready: subscribed || (bot.service == GROK_HOST && routine(&bot.id).is_some()),
                primary: state.primary.as_deref() == Some(bot.id.as_str()),
                pinned: bot.pinned,
                hidden: bot.hidden,
                unread: bot.unread,
            }
        })
        .collect();
    Setup {
        models: Engine::models_installed(&data_dir().join("models")),
        voice: !state.voice.is_empty(),
        address: hub.map(|hub| hub.address().to_string()),
        words: state.words.iter().map(|w| w.name.clone()).collect(),
        assistants,
    }
}

#[tauri::command]
fn view(app: AppHandle, shared: tauri::State<Shared>) -> View {
    let state = State::load(&state_path()).unwrap_or_default();
    // The page asks for the view after each change, so the menu bar name stays current with it.
    if let Some(item) = app.try_state::<TalkItem>() {
        let _ = item.0.set_text(talk_label(&state));
    }
    let setup = snapshot(&shared, &state);
    View {
        page: setup::shown_page(&setup, state.page.as_deref()).to_string(),
        hosts: HOSTS,
        lines: shared.lines.lock().unwrap().clone(),
        history: shared.history.lock().unwrap().clone(),
        listening: shared.listening.load(Ordering::Relaxed),
        pending: shared
            .pending
            .lock()
            .unwrap()
            .iter()
            .map(|p| PendingView {
                bot: p.bot.clone(),
                host: p.host.clone(),
                name: p.name.clone(),
                picture: p.picture.as_deref().and_then(data_url),
                problem: state
                    .check_name(&p.bot, &p.name)
                    .err()
                    .map(|e| e.to_string()),
            })
            .collect(),
        setup,
    }
}

#[tauri::command]
fn open_page(bot: String) -> std::result::Result<(), String> {
    let path = state_path();
    let mut state = State::load(&path).map_err(|e| e.to_string())?;
    if let Ok(shown) = state.bot_mut(&bot) {
        shown.unread = false;
    }
    state.page = Some(bot);
    state.save(&path).map_err(|e| e.to_string())
}

/// A new message brings a hidden bot back to the sidebar. A reply off screen also marks it unread.
fn mark_message(app: &AppHandle, bot: &str, reply: bool) {
    let path = state_path();
    let Ok(mut state) = State::load(&path) else {
        return;
    };
    let on_page = state.page.as_deref() == Some(bot)
        && app
            .get_webview_window(WINDOW)
            .is_some_and(|w| w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false));
    let Ok(changed) = state.bot_mut(bot) else {
        return;
    };
    changed.hidden = false;
    if reply && !on_page {
        changed.unread = true;
    }
    let _ = state.save(&path);
}

#[tauri::command]
fn set_pinned(app: AppHandle, bot: String, pinned: bool) -> CommandResult<()> {
    change_bot(&app, &bot, |b| b.pinned = pinned).map_err(|e| e.to_string())
}

#[tauri::command]
fn set_hidden(app: AppHandle, bot: String, hidden: bool) -> CommandResult<()> {
    change_bot(&app, &bot, |b| b.hidden = hidden).map_err(|e| e.to_string())
}

#[tauri::command]
fn set_unread(app: AppHandle, bot: String, unread: bool) -> CommandResult<()> {
    change_bot(&app, &bot, |b| b.unread = unread).map_err(|e| e.to_string())
}

/// Makes a bot the primary bot. The old primary bot stays pinned, so it keeps its place near the top.
#[tauri::command]
fn set_primary(app: AppHandle, bot: String) -> CommandResult<()> {
    let path = state_path();
    let change = || -> Result<()> {
        let mut state = State::load(&path)?;
        state.bot_mut(&bot)?.hidden = false;
        if let Some(old) = state.primary.replace(bot.clone()).filter(|old| *old != bot)
            && let Ok(old) = state.bot_mut(&old)
        {
            old.pinned = true;
        }
        state.save(&path)
    };
    change().map_err(|e| e.to_string())?;
    let _ = app.emit("changed", ());
    Ok(())
}

/// Deletes a bot from Crewdy: its wake word, icons, and chat. The bot on its host platform stays.
#[tauri::command]
fn delete_bot(app: AppHandle, bot: String) -> CommandResult<()> {
    let path = state_path();
    let remove = || -> Result<()> {
        let mut state = State::load(&path)?;
        if state.primary.as_deref() == Some(bot.as_str()) {
            return Err("Replace the primary bot before you delete it".into());
        }
        state.remove_bot(&bot)?;
        state.save(&path)
    };
    remove().map_err(|e| e.to_string())?;
    for file in [host_icon_path(&bot), alias_icon_path(&bot)] {
        let _ = std::fs::remove_file(file);
    }
    let shared = app.state::<Shared>();
    let mut history = shared.history.lock().unwrap();
    if history.remove(&bot).is_some() {
        save_history(&history);
    }
    drop(history);
    let _ = app.emit("changed", ());
    Ok(())
}

type CommandResult<T> = std::result::Result<T, String>;

fn alias_icon_path(id: &str) -> PathBuf {
    data_dir().join("alias-icons").join(format!("{id}.png"))
}

fn change_bot(app: &AppHandle, id: &str, change: impl FnOnce(&mut state::Bot)) -> Result<()> {
    let path = state_path();
    let mut state = State::load(&path)?;
    change(state.bot_mut(id)?);
    state.save(&path)?;
    let _ = app.emit("changed", ());
    Ok(())
}

/// Records the name 5 times from the live microphone, then makes it the bot's wake word.
fn teach(app: &AppHandle, id: &str, name: &str) -> Result<String> {
    let state = State::load(&state_path())?;
    let name = state.check_name(id, name)?;
    let rate = *app
        .state::<Shared>()
        .rate
        .get()
        .ok_or("The microphone is not ready")?;
    let engine = Engine::load(&data_dir().join("models"))?;
    let (sender, mic) = channel();
    *app.state::<Shared>().training.lock().unwrap() = Some(sender);
    let takes = (1..=TAKES).map(|take| {
        let _ = app.emit("training", take);
        platform::play(Sound::Take);
        while mic.try_recv().is_ok() {}
        let mut audio = Vec::new();
        while audio.len() < rate as usize * TAKE_SECONDS {
            audio.extend(mic.recv().map_err(|_| "Cancelled")?);
        }
        Ok(audio)
    });
    let takes = takes.collect::<Result<Vec<_>>>();
    *app.state::<Shared>().training.lock().unwrap() = None;
    let takes = takes?;
    let _ = app.emit("training", TAKES + 1);
    let word = engine.enroll(&name, &takes, rate)?;
    let voice = engine.embedding(rate, &takes.concat())?;
    let path = state_path();
    let mut state = State::load(&path)?;
    state.rename(id, &name, word, voice)?;
    state.save(&path)?;
    let _ = app.emit("changed", ());
    Ok(name)
}

#[tauri::command]
async fn teach_wake_name(app: AppHandle, bot: String, name: String) -> CommandResult<String> {
    tauri::async_runtime::spawn_blocking(move || {
        teach(&app, &bot, &name).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn stop_teaching(shared: tauri::State<Shared>) {
    // Dropping the sender ends the recording with "Cancelled".
    *shared.training.lock().unwrap() = None;
}

#[tauri::command]
fn set_alias_icon(app: AppHandle, bot: String, png: String) -> CommandResult<()> {
    use base64::Engine as _;
    let bytes = base64::prelude::BASE64_STANDARD
        .decode(png)
        .map_err(|e| e.to_string())?;
    if !bytes.starts_with(PNG_START) || bytes.len() > IMAGE_LIMIT {
        return Err("Use a PNG image under 2 MB".into());
    }
    let path = alias_icon_path(&bot);
    let save = || -> Result<()> {
        std::fs::create_dir_all(path.parent().ok_or("no alias icon folder")?)?;
        std::fs::write(&path, &bytes)?;
        change_bot(&app, &bot, |b| b.alias_icon = Some(state::now()))
    };
    save().map_err(|e| e.to_string())
}

#[tauri::command]
fn remove_alias_icon(app: AppHandle, bot: String) -> CommandResult<()> {
    let _ = std::fs::remove_file(alias_icon_path(&bot));
    change_bot(&app, &bot, |b| b.alias_icon = None).map_err(|e| e.to_string())
}

#[tauri::command]
fn alias_icon(bot: String) -> CommandResult<String> {
    use base64::Engine as _;
    let bytes = std::fs::read(alias_icon_path(&bot)).map_err(|e| e.to_string())?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::prelude::BASE64_STANDARD.encode(bytes)
    ))
}

#[tauri::command]
fn host_icon(bot: String) -> CommandResult<String> {
    let bytes = std::fs::read(host_icon_path(&bot)).map_err(|e| e.to_string())?;
    data_url(&bytes).ok_or_else(|| "not an image".into())
}

fn copy_prompt(app: &AppHandle, bot: &str, host: &str) -> CommandResult<()> {
    let shared = app.state::<Shared>();
    let bridge = shared.bridge.get().ok_or("The bridge is not ready")?;
    app.clipboard()
        .write_text(bridge.hub.pair(bot, host))
        .map_err(|e| e.to_string())
}

/// A prompt typed in the chat, or a choice clicked in it. It goes the same way as a spoken prompt.
#[tauri::command]
async fn send_prompt(app: AppHandle, bot: String, text: String) -> CommandResult<()> {
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("Type a prompt first".into());
    }
    if text.chars().count() > TYPED_LIMIT {
        return Err(format!("Use {TYPED_LIMIT} characters or fewer"));
    }
    if State::load(&state_path())
        .ok()
        .and_then(|state| state.bot(&bot).cloned())
        .is_none()
    {
        return Err("This bot is not in your crew".into());
    }
    remember_prompt(&app, &bot, &text);
    show(&app, PROMPT, format!("{}: {text}", bot_name(&bot)));
    blocking(move || deliver(bot, text, &app))
        .await
        .inspect_err(|_| platform::play(Sound::Refused))
}

/// Asks a bot for its hello and first question, the same prompt that a new bot gets.
#[tauri::command]
async fn ask_intro(app: AppHandle, bot: String) -> CommandResult<()> {
    blocking(move || {
        app.state::<Shared>()
            .bridge
            .get()
            .ok_or("The bridge is not ready")?
            .hub
            .ask(&bot, INTRO_PROMPT)?;
        show(&app, STATUS, format!("Waiting for {}", bot_name(&bot)));
        Ok(())
    })
    .await
}

/// The microphone button: the next words go to this bot, with no wake word.
#[tauri::command]
fn dictate(shared: tauri::State<Shared>, bot: String, task: Option<bool>) -> CommandResult<()> {
    if !shared.listening.load(Ordering::Relaxed) {
        return Err("Wake names are paused. Click Paused in the top bar to listen again.".into());
    }
    shared.task.store(task.unwrap_or(false), Ordering::Relaxed);
    *shared.dictate.lock().unwrap() = Some(bot);
    Ok(())
}

/// Share: the chat with one bot, as plain text on the clipboard.
#[tauri::command]
fn copy_chat(app: AppHandle, bot: String) -> CommandResult<()> {
    let name = bot_name(&bot);
    let history = app
        .state::<Shared>()
        .history
        .lock()
        .unwrap()
        .get(&bot)
        .cloned()
        .unwrap_or_default();
    if history.is_empty() {
        return Err("This chat is empty".into());
    }
    let text = history
        .iter()
        .flat_map(|e| [("You", &e.prompt), (name.as_str(), &e.answer)])
        .filter(|(_, line)| !line.is_empty())
        .map(|(who, line)| format!("{who}: {line}"))
        .collect::<Vec<_>>()
        .join("\n\n");
    app.clipboard().write_text(text).map_err(|e| e.to_string())
}

/// The setup prompt that connects a bot that Crewdy already has.
#[tauri::command]
fn copy_setup(app: AppHandle, bot: String) -> CommandResult<String> {
    let host = State::load(&state_path())
        .ok()
        .and_then(|state| state.bot(&bot).map(|b| b.service.clone()))
        .ok_or("Crewdy has no such bot")?;
    copy_prompt(&app, &bot, &host)?;
    Ok("Setup prompt copied".into())
}

/// The setup prompt that connects new bots. Each bot that gets it shows in the Add Bot list.
#[tauri::command]
fn copy_join_setup(app: AppHandle, host: String) -> CommandResult<String> {
    if !HOSTS.contains(&host.as_str()) {
        return Err(format!("Crewdy cannot import from {host}"));
    }
    let shared = app.state::<Shared>();
    let bridge = shared.bridge.get().ok_or("The bridge is not ready")?;
    app.clipboard()
        .write_text(bridge.hub.invite(&host))
        .map_err(|e| e.to_string())?;
    Ok(format!(
        "Setup prompt copied. Paste it into each bot that you want on {host} in the next 15 minutes"
    ))
}

/// Adds the chosen bots and drops the others from the list.
#[tauri::command]
fn import_bots(app: AppHandle, bots: Vec<String>) -> CommandResult<usize> {
    let shared = app.state::<Shared>();
    let chosen: Vec<Pending> = std::mem::take(&mut *shared.pending.lock().unwrap())
        .into_iter()
        .filter(|p| bots.contains(&p.bot))
        .collect();
    let import = || -> Result<()> {
        let path = state_path();
        let mut state = State::load(&path)?;
        for pending in &chosen {
            let mut bot = Bot::new(&pending.bot, &pending.host, &pending.name);
            if let Some(bytes) = &pending.picture {
                save_host_icon(&pending.bot, bytes)?;
                bot.icon = Some(state::now());
            }
            state.bots.push(bot);
        }
        state.save(&path)
    };
    import().map_err(|e| e.to_string())?;
    if let Some(bridge) = shared.bridge.get() {
        for pending in &chosen {
            let new = shared
                .history
                .lock()
                .unwrap()
                .get(&pending.bot)
                .is_none_or(Vec::is_empty);
            if new && let Err(error) = bridge.hub.ask(&pending.bot, INTRO_PROMPT) {
                show(&app, STATUS, error.to_string());
            }
        }
    }
    let _ = app.emit("changed", ());
    Ok(chosen.len())
}

#[tauri::command]
fn voices(shared: tauri::State<Shared>) -> Vec<String> {
    shared.voices.get_or_init(platform::voices).clone()
}

/// Saves the voice and speed of a bot, then reads a short line with them.
#[tauri::command]
fn set_voice(app: AppHandle, bot: String, voice: Option<String>, speed: f32) -> CommandResult<()> {
    let shared = app.state::<Shared>();
    if voice
        .as_ref()
        .is_some_and(|v| !shared.voices.get_or_init(platform::voices).contains(v))
    {
        return Err("This voice is not on this computer".into());
    }
    if !SPEEDS.contains(&speed) {
        return Err("Use a speed from 0.5x to 2x".into());
    }
    let mut name = String::new();
    change_bot(&app, &bot, |b| {
        b.voice = voice.clone();
        b.speed = Some(speed);
        name = b.shown_name().to_string();
    })
    .map_err(|e| e.to_string())?;
    platform::speak(&format!("Hi, I am {name}."), voice.as_deref(), speed)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn open_setup(shared: tauri::State<Shared>) -> CommandResult<()> {
    let url = shared
        .setup_url
        .get()
        .ok_or("The setup page is not ready")?;
    platform::open(url).map_err(|e| e.to_string())
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

/// Asks each connected bot to say its name and picture again.
#[tauri::command]
async fn sync_bots(app: AppHandle) -> CommandResult<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let shared = app.state::<Shared>();
        let hub = &shared.bridge.get().ok_or("The bridge is not ready")?.hub;
        let state = State::load(&state_path()).map_err(|e| e.to_string())?;
        let asked = state
            .bots
            .iter()
            .filter(|bot| hub.connection(&bot.id).0 && hub.sync(&bot.id).is_ok())
            .count();
        Ok(match asked {
            0 => "No bot is connected yet".to_string(),
            1 => "Asked 1 bot for its name and picture".to_string(),
            n => format!("Asked {n} bots for their names and pictures"),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
struct AccountView {
    configured: bool,
    signed_in: bool,
    email: Option<String>,
    display_name: Option<String>,
    /// The account picture as a data URL, because the page loads only local images.
    picture: Option<String>,
    plan: Option<String>,
    callback: String,
}

/// Runs a slow job off the main thread, as Tauri asks for network work.
async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> Result<T> + Send + 'static,
) -> CommandResult<T> {
    tauri::async_runtime::spawn_blocking(move || job().map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn account_view() -> CommandResult<AccountView> {
    blocking(|| {
        let session = account::session();
        let profile = session.as_ref().and_then(|s| account::profile(s).ok());
        let picture = session
            .as_ref()
            .and_then(|s| s.avatar_url.as_deref())
            .and_then(avatar);
        Ok(AccountView {
            configured: account::configured(),
            signed_in: session.is_some(),
            display_name: profile
                .as_ref()
                .and_then(|p| p.display_name.clone())
                .or_else(|| session.as_ref().and_then(|s| s.name.clone())),
            email: session.map(|s| s.email),
            picture,
            plan: profile.map(|p| p.plan),
            callback: format!("http://127.0.0.1:{}/auth/callback", account::CALLBACK_PORT),
        })
    })
    .await
}

/// The account picture loads once for each address, then stays in memory.
fn avatar(url: &str) -> Option<String> {
    static CACHE: Mutex<Option<(String, Option<String>)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap();
    if let Some((cached, picture)) = cache.as_ref()
        && cached == url
    {
        return picture.clone();
    }
    let picture = account::fetch_avatar(url).as_deref().and_then(data_url);
    *cache = Some((url.to_string(), picture.clone()));
    picture
}

fn check_email(email: &str) -> Result<()> {
    let (name, domain) = email.split_once('@').ok_or("Type a full email address")?;
    if name.is_empty() || !domain.contains('.') || email.chars().any(char::is_whitespace) {
        return Err("Type a full email address".into());
    }
    Ok(())
}

/// After a sign-in, the bots on this computer and in the account become one list.
fn signed_in(app: &AppHandle, session: &Session) {
    if let Err(error) = merge_bots(app, session) {
        show(app, STATUS, format!("Bot sync: {error}"));
    }
    let _ = app.emit("account", ());
}

fn rows(state: &State) -> Vec<BotRow> {
    state
        .bots
        .iter()
        .map(|bot| BotRow {
            bot_id: bot.id.clone(),
            host: bot.service.clone(),
            name: bot.name.clone(),
            alias_name: bot.alias_name.clone(),
            voice: bot.voice.clone(),
            speed: bot.speed,
            pinned: bot.pinned,
            hidden: bot.hidden,
            is_primary: state.primary.as_deref() == Some(bot.id.as_str()),
        })
        .collect()
}

/// Adds the account's bots that this computer does not have. They show as not connected
/// until their setup prompt runs again, because a connection stays on the computer that made it.
fn merge_bots(app: &AppHandle, session: &Session) -> Result<()> {
    let path = state_path();
    let mut state = State::load(&path)?;
    for row in account::pull_bots(session)? {
        // This computer keeps its own primary bot. The account's primary fills in only when this computer has none.
        if row.is_primary
            && state.primary.is_none()
            && (state.bot(&row.bot_id).is_some() || HOSTS.contains(&row.host.as_str()))
        {
            state.primary = Some(row.bot_id.clone());
        }
        if state.bot(&row.bot_id).is_none() && HOSTS.contains(&row.host.as_str()) {
            let mut bot = Bot::new(&row.bot_id, &row.host, &row.name);
            bot.alias_name = row.alias_name;
            bot.voice = row.voice;
            bot.speed = row.speed;
            bot.pinned = row.pinned;
            bot.hidden = row.hidden;
            state.bots.push(bot);
        }
    }
    state.save(&path)?;
    let list = rows(&state);
    account::push_bots(session, &list)?;
    *app.state::<Shared>().synced.lock().unwrap() = Some(list);
    let _ = app.emit("changed", ());
    Ok(())
}

/// Sends the bot list to the account when it changes.
fn sync_loop(app: &AppHandle) -> Result<()> {
    loop {
        thread::sleep(SYNC_EVERY);
        let Some(session) = account::session() else {
            continue;
        };
        let list = rows(&State::load(&state_path())?);
        let shared = app.state::<Shared>();
        if shared.synced.lock().unwrap().as_ref() == Some(&list) {
            continue;
        }
        if account::push_bots(&session, &list).is_ok() {
            *shared.synced.lock().unwrap() = Some(list);
        }
    }
}

#[tauri::command]
async fn sign_up(app: AppHandle, email: String, password: String) -> CommandResult<String> {
    blocking(move || {
        check_email(&email)?;
        if password.chars().count() < 8 {
            return Err("Use a password of 8 or more characters".into());
        }
        Ok(match account::sign_up(&email, &password)? {
            Some(session) => {
                signed_in(&app, &session);
                "Your account is ready".to_string()
            }
            None => "Open the email from Crewdy to confirm your account, then log in".to_string(),
        })
    })
    .await
}

#[tauri::command]
async fn log_in(app: AppHandle, email: String, password: String) -> CommandResult<String> {
    blocking(move || {
        check_email(&email)?;
        let session = account::log_in(&email, &password)?;
        signed_in(&app, &session);
        Ok("You are logged in".to_string())
    })
    .await
}

/// Waits in the background for the browser to come back, so the sheet stays free.
fn wait_for_callback(app: AppHandle, listener: TcpListener, verifier: String) {
    thread::spawn(move || match account::finish(listener, &verifier) {
        Ok(session) => signed_in(&app, &session),
        Err(error) => {
            let _ = app.emit("account-error", error.to_string());
        }
    });
}

#[tauri::command]
async fn magic_link(app: AppHandle, email: String) -> CommandResult<String> {
    blocking(move || {
        check_email(&email)?;
        let listener = account::callback_listener()?;
        let (verifier, challenge) = account::pkce();
        account::send_magic_link(&email, &challenge)?;
        wait_for_callback(app, listener, verifier);
        Ok(format!(
            "Open the link that Crewdy sent to {email} on this computer"
        ))
    })
    .await
}

#[tauri::command]
async fn sign_in_with(app: AppHandle, provider: String) -> CommandResult<String> {
    blocking(move || {
        let (verifier, challenge) = account::pkce();
        let url = account::provider_url(&provider, &challenge)?;
        let listener = account::callback_listener()?;
        platform::open(&url)?;
        wait_for_callback(app, listener, verifier);
        Ok("Finish the sign-in in your browser".to_string())
    })
    .await
}

#[tauri::command]
async fn log_out(app: AppHandle) -> CommandResult<()> {
    blocking(move || {
        account::log_out()?;
        *app.state::<Shared>().synced.lock().unwrap() = None;
        let _ = app.emit("account", ());
        Ok(())
    })
    .await
}

#[tauri::command]
fn settings() -> Settings {
    Settings::load()
}

/// Saves the settings and puts each one in force at once.
#[tauri::command]
fn set_settings(app: AppHandle, settings: Settings) -> CommandResult<()> {
    let shared = app.state::<Shared>();
    if settings
        .voice
        .as_ref()
        .is_some_and(|v| !shared.voices.get_or_init(platform::voices).contains(v))
    {
        return Err("This voice is not on this computer".into());
    }
    let old = Settings::load();
    settings.save().map_err(|e| e.to_string())?;
    if old.launch_at_login != settings.launch_at_login {
        platform::set_launch_at_login(settings.launch_at_login).map_err(|e| e.to_string())?;
    }
    apply_settings(&app, &settings);
    if old.listening != settings.listening {
        show(&app, STATUS, idle_status(settings.listening));
    }
    if (old.voice.as_ref(), old.speed) != (settings.voice.as_ref(), settings.speed) {
        platform::speak(
            "This is my voice.",
            settings.voice.as_deref(),
            settings.speed,
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn apply_settings(app: &AppHandle, settings: &Settings) {
    app.state::<Shared>()
        .listening
        .store(settings.listening, Ordering::Relaxed);
    if let Some(item) = app.try_state::<ListenItem>() {
        let _ = item.0.set_text(listen_label(settings.listening));
    }
    if let Some(tray) = app.tray_by_id(TRAY) {
        let _ = tray.set_visible(settings.menu_bar);
    }
    if let Some(window) = app.get_webview_window(WINDOW) {
        let _ = window.set_theme(match settings.appearance.as_str() {
            "light" => Some(tauri::Theme::Light),
            "dark" => Some(tauri::Theme::Dark),
            _ => None,
        });
    }
}

#[tauri::command]
fn clear_history(app: AppHandle) {
    app.state::<Shared>().history.lock().unwrap().clear();
    let _ = std::fs::remove_file(history_path());
    let _ = app.emit("changed", ());
}

#[tauri::command]
fn open_link(name: String) -> CommandResult<()> {
    let (_, url) = LINKS
        .iter()
        .find(|(n, _)| *n == name)
        .ok_or("Crewdy has no such link")?;
    platform::open(url).map_err(|e| e.to_string())
}

/// Copy on a message or a code block.
#[tauri::command]
fn copy_text(app: AppHandle, text: String) -> CommandResult<()> {
    app.clipboard().write_text(text).map_err(|e| e.to_string())
}

/// Read aloud on a reply, with the voice and speed of its bot.
#[tauri::command]
async fn speak_text(bot: String, text: String) -> CommandResult<()> {
    blocking(move || {
        let settings = Settings::load();
        let state = State::load(&state_path())?;
        let bot = state.bot(&bot);
        let spoken: String = text.chars().take(SPOKEN_TEXT_LIMIT).collect();
        platform::speak(
            &spoken,
            bot.and_then(|b| b.voice.as_deref())
                .or(settings.voice.as_deref()),
            bot.and_then(|b| b.speed).unwrap_or(settings.speed),
        )?;
        Ok(())
    })
    .await
}

/// A link in a bot reply. Only a web link opens, so a reply cannot start a file or an app.
/// Saves the webhook URL and key of a Grok bot's routine, so Crewdy can wake that bot.
#[tauri::command]
fn save_routine(app: AppHandle, bot: String, url: String, key: String) -> CommandResult<()> {
    let (url, key) = (url.trim(), key.trim());
    if !url.starts_with("https://") || url.len() > 2048 || url.chars().any(char::is_whitespace) {
        return Err("Paste the webhook URL from the routine. It starts with https://".into());
    }
    if key.is_empty() || key.len() > 512 || key.chars().any(char::is_whitespace) {
        return Err("Paste the key from the routine".into());
    }
    if State::load(&state_path())
        .ok()
        .and_then(|state| state.bot(&bot).cloned())
        .is_none()
    {
        return Err("This bot is not in your crew".into());
    }
    let id = bot.to_lowercase();
    platform::set_secret(&format!("crewdy-{id}-url"), url).map_err(|e| e.to_string())?;
    platform::set_secret(&format!("crewdy-{id}-key"), key).map_err(|e| e.to_string())?;
    let _ = app.emit("changed", ());
    Ok(())
}

#[tauri::command]
fn copy_server_url(app: AppHandle) -> CommandResult<String> {
    let shared = app.state::<Shared>();
    let bridge = shared.bridge.get().ok_or("The bridge is not ready")?;
    app.clipboard()
        .write_text(bridge.hub.server_url())
        .map_err(|e| e.to_string())?;
    Ok("Server URL copied".into())
}

#[tauri::command]
fn open_url(url: String) -> CommandResult<()> {
    let web = url.starts_with("https://") || url.starts_with("http://");
    if !web || url.len() > 2048 || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Crewdy opens only web links".into());
    }
    platform::open(&url).map_err(|e| e.to_string())
}

#[derive(Serialize)]
struct About {
    version: String,
    data_folder: String,
}

#[tauri::command]
fn about(app: AppHandle) -> About {
    About {
        version: app.package_info().version.to_string(),
        data_folder: data_dir().display().to_string(),
    }
}

fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(WINDOW) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Window commands that the page runs. The macOS menu bar lists them, as Mac apps do.
#[cfg(target_os = "macos")]
const VIEW_COMMANDS: [(&str, &str, &str); 4] = [
    ("back", "Back", "Cmd+["),
    ("forward", "Forward", "Cmd+]"),
    ("toggle-sidebar", "Toggle Sidebar", "Ctrl+Cmd+S"),
    ("toggle-details", "Toggle Details", "Alt+Cmd+I"),
];

#[cfg(target_os = "macos")]
fn app_menu(app: &AppHandle) -> Result<()> {
    let menu = Menu::default(app)?;
    let items = VIEW_COMMANDS
        .map(|(id, text, keys)| MenuItem::with_id(app, id, text, true, Some(keys)))
        .into_iter()
        .collect::<tauri::Result<Vec<_>>>()?;
    // AppKit puts one menu item in one place only, so each separator is its own item.
    let gaps = [
        PredefinedMenuItem::separator(app)?,
        PredefinedMenuItem::separator(app)?,
    ];
    for kind in menu.items()? {
        if let Some(view) = kind.as_submenu()
            && view.text()? == "View"
        {
            view.prepend_items(&[
                &items[0], &items[1], &gaps[0], &items[2], &items[3], &gaps[1],
            ])?;
        }
    }
    app.set_menu(menu)?;
    app.on_menu_event(|app, event| {
        let id = event.id().as_ref();
        if VIEW_COMMANDS.iter().any(|(command, ..)| *command == id) {
            let _ = app.emit_to(WINDOW, "menu", id);
        }
    });
    Ok(())
}

fn start(app: &mut tauri::App) -> Result<()> {
    let handle = app.handle().clone();
    let lines = [
        "Starting",
        "No prompts yet",
        "No replies yet",
        "No prompts this week",
    ];
    *handle.state::<Shared>().lines.lock().unwrap() = lines.map(String::from);
    let lines = lines
        .map(|text| MenuItem::new(&handle, text, false, None::<&str>))
        .into_iter()
        .collect::<tauri::Result<Vec<_>>>()?;
    let item = |id: &str, text: &str| MenuItem::with_id(&handle, id, text, true, None::<&str>);
    let talk = item(
        "talk",
        &talk_label(&State::load(&state_path()).unwrap_or_default()),
    )?;
    let listen_toggle = item("listen", listen_label(Settings::load().listening))?;
    let menu = Menu::new(&handle)?;
    for line in &lines {
        menu.append(line)?;
    }
    menu.append_items(&[
        &PredefinedMenuItem::separator(&handle)?,
        &item("open", "Open Crewdy")?,
        &talk,
        &listen_toggle,
        &item("setup", "Set Up Bots in Browser")?,
        &item("sync", "Sync Bots…")?,
        &PredefinedMenuItem::separator(&handle)?,
        &item("quit", "Quit Crewdy")?,
    ])?;
    handle.manage(ListenItem(listen_toggle));
    handle.manage(TalkItem(talk));
    handle.manage(MenuLines(
        lines.try_into().map_err(|_| "the menu needs 4 lines")?,
    ));
    TrayIconBuilder::with_id(TRAY)
        .icon(tauri::image::Image::from_bytes(include_bytes!(
            "../Resources/icons/tray.png"
        ))?)
        // macOS tints a template icon to match a light or dark menu bar.
        .icon_as_template(true)
        .tooltip("Crewdy")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show_window(app),
            "talk" => match State::load(&state_path()).ok().and_then(|s| s.primary) {
                Some(bot) if app.state::<Shared>().listening.load(Ordering::Relaxed) => {
                    *app.state::<Shared>().dictate.lock().unwrap() = Some(bot);
                }
                Some(_) => show(
                    app,
                    STATUS,
                    "Wake names paused. Resume Listening first.".into(),
                ),
                None => {
                    show_window(app);
                    show(app, STATUS, "Choose a primary bot first".into());
                }
            },
            "listen" => {
                let mut settings = Settings::load();
                settings.listening = !settings.listening;
                match set_settings(app.clone(), settings) {
                    Ok(()) => {
                        let _ = app.emit("changed", ());
                    }
                    Err(error) => show(app, STATUS, error),
                }
            }
            "quit" => app.exit(0),
            "setup" => {
                let _ = open_setup(app.state());
            }
            "sync" => {
                show_window(app);
                let _ = app.emit_to(WINDOW, "menu", "sync");
            }
            _ => {}
        })
        .build(&handle)?;

    let setup_listener = TcpListener::bind("127.0.0.1:0")?;
    let _ = handle
        .state::<Shared>()
        .setup_url
        .set(format!("http://{}/", setup_listener.local_addr()?));
    let page_app = handle.clone();
    thread::spawn(move || {
        setup::serve(setup_listener, move || {
            let state = State::load(&state_path()).unwrap_or_default();
            snapshot(&page_app.state::<Shared>(), &state)
        })
    });
    let tasks: [fn(&AppHandle) -> Result<()>; 3] = [listen, start_bridge, sync_loop];
    for task in tasks {
        let app = handle.clone();
        thread::spawn(move || {
            if let Err(error) = task(&app) {
                show(&app, STATUS, error.to_string());
            }
        });
    }

    #[cfg(target_os = "macos")]
    app_menu(&handle)?;

    // Crewdy opens on the primary bot, as a messages app opens on its main chat.
    let path = state_path();
    if let Ok(mut state) = State::load(&path)
        && state.primary.is_some()
        && state.page != state.primary
    {
        state.page = state.primary.clone();
        state.save(&path)?;
    }
    let window = WebviewWindowBuilder::new(&handle, WINDOW, WebviewUrl::App("index.html".into()))
        .title("Crewdy")
        .inner_size(1180.0, 720.0)
        .min_inner_size(820.0, 520.0);
    // On macOS the page draws its own top bar under the window buttons.
    #[cfg(target_os = "macos")]
    let window = window
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true)
        .traffic_light_position(tauri::LogicalPosition::new(16.0, 19.0));
    window.build()?;
    apply_settings(&handle, &Settings::load());
    show_window(&handle);
    Ok(())
}

fn run_app() -> Result<()> {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(Shared {
            history: Mutex::new(load_history()),
            ..Shared::default()
        })
        .invoke_handler(tauri::generate_handler![
            view,
            open_page,
            copy_setup,
            copy_join_setup,
            copy_server_url,
            save_routine,
            open_setup,
            quit_app,
            voices,
            set_voice,
            import_bots,
            sync_bots,
            host_icon,
            teach_wake_name,
            stop_teaching,
            set_alias_icon,
            remove_alias_icon,
            alias_icon,
            account_view,
            sign_up,
            log_in,
            magic_link,
            sign_in_with,
            log_out,
            settings,
            set_settings,
            clear_history,
            send_prompt,
            ask_intro,
            dictate,
            copy_chat,
            open_link,
            open_url,
            set_pinned,
            set_hidden,
            set_unread,
            set_primary,
            delete_bot,
            copy_text,
            speak_text,
            about
        ])
        .setup(|app| start(app).map_err(|error| error as Box<dyn std::error::Error>))
        .on_window_event(|window, event| {
            // Closing the window keeps Crewdy listening in the menu bar.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!())?;
    app.run(|app, event| match event {
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show_window(app),
        RunEvent::Exit => {
            if let Some(bridge) = app.state::<Shared>().bridge.get()
                && let Some(tunnel) = bridge.tunnel.lock().unwrap().as_mut()
            {
                let _ = tunnel.kill();
            }
        }
        _ => {}
    });
    Ok(())
}

fn main() -> Result<()> {
    crewdy::move_old_data()?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        None => run_app(),
        Some((command, name)) if command == "add" && !name.is_empty() => add_word(&name.join(" ")),
        _ => Err("usage: crewdy [add <name>]".into()),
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
        state.bots.push(Bot::new("NOVA", "Dot", "Nova"));
        state.primary = Some("NOVA".into());
        assert_eq!(talk_label(&state), "Talk to Nova");
    }

    #[test]
    fn account_rows_carry_pinned_hidden_and_the_one_primary_bot() {
        let mut state = State::default();
        let mut first = Bot::new("NOVA", "Dot", "Nova");
        first.pinned = true;
        let mut second = Bot::new("GROK", "Grok Bot", "Grok");
        second.hidden = true;
        state.bots = vec![first, second];
        state.primary = Some("GROK".into());
        let flags: Vec<_> = rows(&state)
            .iter()
            .map(|row| (row.bot_id.clone(), row.pinned, row.hidden, row.is_primary))
            .collect();
        assert_eq!(
            flags,
            [
                ("NOVA".into(), true, false, false),
                ("GROK".into(), false, true, true)
            ]
        );
    }
}
