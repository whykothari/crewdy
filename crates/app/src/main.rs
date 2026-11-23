//! The Crewdy desktop app: a Tauri shell around crewdy-core. Keep this crate thin. Each command checks its input,
//! calls core, and tells the window that something changed. The logic goes in crates/core.

use crewdy_core::harness::{self, Reply};
use crewdy_core::history::History;
use crewdy_core::platform::{self, Sound};
use crewdy_core::speech::{Engine, Event, Listener, VOICE_MATCH};
use crewdy_core::state::{self, Bot, State};
use crewdy_core::{Result, avatars_dir, data_dir, models_dir, settings, state_path};
use crewdy_protocol::{About, BotView, CHANGED, LINES, MENU, Settings, TRAINING, View};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_clipboard_manager::ClipboardExt;

const STATUS: usize = 0;
const PROMPT: usize = 1;
const REPLY: usize = 2;
const WEEK: usize = 3;
/// How often a paused Crewdy checks whether it must open the microphone again.
const MIC_IDLE: Duration = Duration::from_millis(200);
/// The room still echoes Crewdy's voice for a moment after it stops reading aloud.
const OWN_VOICE_TAIL: Duration = Duration::from_millis(500);
const TAKES: usize = 5;
/// A take starts at the tone, so it leaves time to react before the name.
const TAKE_SECONDS: usize = 3;
const VOICE_SECONDS: usize = 8;
const VOICE_SENTENCE: &str = "The quick brown fox jumps over the lazy dog, and then the team reviews the plan for next week.";
const MENU_TEXT_LIMIT: usize = 90;
const SPOKEN_TEXT_LIMIT: usize = 600;
/// Room for a typed prompt and the text files attached to it.
const TYPED_LIMIT: usize = 20_000;
/// Teach a task: the spoken steps go to the bot with this request in front.
const TASK_PROMPT: &str = "Learn this task. When I ask for it by name later, do it the same way, \
    and ask me about any step that is not clear. The task: ";
const IMAGE_LIMIT: usize = 2 * 1024 * 1024;
const PNG_START: &[u8] = b"\x89PNG\r\n\x1a\n";
const WINDOW: &str = "main";
const TRAY: &str = "main";
/// Support links. Replace them when the Crewdy site is live.
const LINKS: [(&str, &str); 3] = [
    ("help", "https://crewdy.example/help"),
    (
        "feedback",
        "mailto:feedback@example.com?subject=Crewdy%20feedback",
    ),
    ("privacy", "https://crewdy.example/privacy"),
];

type CommandResult<T> = std::result::Result<T, String>;

struct Shared {
    lines: Mutex<[String; LINES]>,
    history: Mutex<History>,
    voices: OnceLock<Vec<String>>,
    /// While a wake name is taught, the microphone audio goes here and not to the wake word model.
    training: Mutex<Option<Sender<Vec<f32>>>>,
    rate: OnceLock<i32>,
    /// False while the person pauses listening in Settings.
    listening: AtomicBool,
    /// A bot whose next prompt the person starts with the microphone button, with no wake word.
    dictate: Mutex<Option<String>>,
    /// The next spoken prompt is a task to learn, from Teach a task.
    task: AtomicBool,
}

struct MenuLines([MenuItem<tauri::Wry>; LINES]);

/// The menu bar item that pauses or resumes listening. Its text follows the setting.
struct ListenItem(MenuItem<tauri::Wry>);

/// The menu bar item that talks to the primary bot. It names the bot, so the person knows who hears them.
struct TalkItem(MenuItem<tauri::Wry>);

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

fn talk_label(state: &State) -> String {
    state
        .primary
        .as_deref()
        .and_then(|id| state.bot(id))
        .map_or_else(
            || "Choose a Primary Bot…".into(),
            |bot| format!("Talk to {}", bot.name),
        )
}

fn history_path() -> PathBuf {
    data_dir().join("history.json")
}

fn avatar_path(id: &str) -> PathBuf {
    avatars_dir().join(format!("{id}.png"))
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
    let _ = app.emit(CHANGED, ());
}

fn change_state(app: &AppHandle, change: impl FnOnce(&mut State) -> Result<()>) -> Result<()> {
    let path = state_path();
    let mut state = State::load(&path)?;
    change(&mut state)?;
    state.save(&path)?;
    let _ = app.emit(CHANGED, ());
    Ok(())
}

fn change_bot(app: &AppHandle, id: &str, change: impl FnOnce(&mut Bot)) -> Result<()> {
    change_state(app, |state| {
        change(state.bot_mut(id)?);
        Ok(())
    })
}

/// The name people see for a bot ID, which stays the same after a rename.
fn bot_name(id: &str) -> String {
    State::load(&state_path())
        .ok()
        .and_then(|state| state.bot(id).map(|bot| bot.name.clone()))
        .unwrap_or_else(|| id.to_string())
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

fn remember_prompt(app: &AppHandle, bot: &str, prompt: &str) {
    app.state::<Shared>()
        .history
        .lock()
        .unwrap()
        .add_prompt(bot, prompt);
    mark_message(app, bot, false);
    let _ = app.emit(CHANGED, ());
}

fn speak_as(bot: Option<&Bot>, text: &str) -> std::io::Result<()> {
    let settings = settings::load();
    let spoken: String = text.chars().take(SPOKEN_TEXT_LIMIT).collect();
    platform::speak(
        &spoken,
        bot.and_then(|b| b.voice.as_deref())
            .or(settings.voice.as_deref()),
        bot.and_then(|b| b.speed).unwrap_or(settings.speed),
    )
}

/// Saves a reply, shows it, and reads it aloud.
fn answered(app: &AppHandle, bot: &str, reply: Reply) {
    app.state::<Shared>()
        .history
        .lock()
        .unwrap()
        .add_answer(bot, &reply.text, reply.choices);
    mark_message(app, bot, true);
    show(app, REPLY, format!("{}: {}", bot_name(bot), reply.text));
    let listening = app.state::<Shared>().listening.load(Ordering::Relaxed);
    show(app, STATUS, idle_status(listening));
    if settings::load().speak_replies {
        let state = State::load(&state_path()).unwrap_or_default();
        if let Err(error) = speak_as(state.bot(bot), &reply.text) {
            show(app, STATUS, error.to_string());
        }
    }
}

/// Sends a prompt to the bot's harness. The answer comes on another thread, so the caller does not wait for it.
fn deliver(bot: String, text: String, app: &AppHandle) -> Result<()> {
    let path = state_path();
    let mut state = State::load(&path)?;
    let found = state.bot(&bot).ok_or("This bot is not in your crew")?;
    let (name, harness) = (found.name.clone(), found.harness.clone());
    let harness = harness::find(&harness).ok_or_else(|| format!("Crewdy has no harness {harness}"))?;
    let count = state.record_send();
    state.save(&path)?;
    show(app, WEEK, week_line(count));
    platform::play(Sound::Sent);
    show(app, STATUS, format!("Waiting for {name}"));
    let app = app.clone();
    thread::spawn(move || match harness.ask(&name, &text) {
        Ok(reply) => answered(&app, &bot, reply),
        Err(error) => {
            platform::play(Sound::Refused);
            show(&app, STATUS, format!("{name}: {error}"));
        }
    });
    Ok(())
}

/// The ID and the name of the bot that a wake word belongs to.
fn bot_for_word(word: &str) -> (String, String) {
    State::load(&state_path())
        .ok()
        .and_then(|state| {
            state
                .bot_for_word(word)
                .map(|bot| (bot.id.clone(), bot.name.clone()))
        })
        .unwrap_or_else(|| (word.to_string(), word.to_string()))
}

fn handle(event: Event, app: &AppHandle) {
    match event {
        Event::Woke(word) => {
            if settings::load().wake_sound {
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
            if let Err(error) = deliver(bot, text, app) {
                platform::play(Sound::Refused);
                show(app, STATUS, error.to_string());
            }
        }
    }
}

/// The microphone is open only while Crewdy listens for wake names or records a wake name.
fn needs_mic(app: &AppHandle) -> bool {
    let shared = app.state::<Shared>();
    shared.listening.load(Ordering::Relaxed) || shared.training.lock().unwrap().is_some()
}

fn listen(app: &AppHandle) -> Result<()> {
    let engine = Engine::load(&models_dir())?;
    let rate = platform::mic_rate()?;
    let _ = app.state::<Shared>().rate.set(rate);
    let mut listener = Listener::new(&engine, rate)?;
    let (mut words, mut last_check) = (None, Instant::now() - Duration::from_secs(2));
    let mut own_voice = Instant::now() - OWN_VOICE_TAIL;
    let paused = !app.state::<Shared>().listening.load(Ordering::Relaxed);
    show(app, STATUS, idle_status(!paused));
    loop {
        // While paused, the stream is closed, so macOS shows no microphone in use.
        if !needs_mic(app) {
            thread::sleep(MIC_IDLE);
            continue;
        }
        let (stream, mic, _) = platform::open_mic()?;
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
                    show(app, STATUS, format!("Listening for {}", bot.name));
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

/// Teaches a wake word from the command line: `crewdy add <name>`.
fn add_word(name: &str) -> Result<()> {
    let engine = Engine::load(&models_dir())?;
    let (_stream, mic, rate) = platform::open_mic()?;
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

/// Records the name 5 times from the live microphone, then makes it the bot's name and wake word.
fn teach(app: &AppHandle, id: &str, name: &str) -> Result<String> {
    let state = State::load(&state_path())?;
    let name = state.check_name(id, name)?;
    let rate = *app
        .state::<Shared>()
        .rate
        .get()
        .ok_or("The microphone is not ready")?;
    let engine = Engine::load(&models_dir())?;
    let (sender, mic) = channel();
    *app.state::<Shared>().training.lock().unwrap() = Some(sender);
    let takes = (1..=TAKES).map(|take| {
        let _ = app.emit(TRAINING, take);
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
    let _ = app.emit(TRAINING, TAKES + 1);
    let word = engine.enroll(&name, &takes, rate)?;
    let voice = engine.embedding(rate, &takes.concat())?;
    change_state(app, |state| state.rename(id, &name, word, voice))?;
    Ok(name)
}

/// Runs a slow job off the main thread.
async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> Result<T> + Send + 'static,
) -> CommandResult<T> {
    tauri::async_runtime::spawn_blocking(move || job().map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

fn bot_view(state: &State, bot: &Bot) -> BotView {
    BotView {
        id: bot.id.clone(),
        name: bot.name.clone(),
        harness: bot.harness.clone(),
        harness_name: harness::find(&bot.harness)
            .map_or_else(|| bot.harness.clone(), |h| h.name().into()),
        avatar: bot.avatar,
        voice: bot.voice.clone(),
        speed: bot.speed.unwrap_or(1.0),
        name_problem: state.check_name(&bot.id, &bot.name).err().map(|e| e.to_string()),
        has_word: state.has_word(bot),
        primary: state.primary.as_deref() == Some(bot.id.as_str()),
        pinned: bot.pinned,
        hidden: bot.hidden,
        unread: bot.unread,
    }
}

#[tauri::command]
fn view(app: AppHandle, shared: tauri::State<Shared>) -> View {
    let state = State::load(&state_path()).unwrap_or_default();
    // The page asks for the view after each change, so the menu bar name stays current with it.
    if let Some(item) = app.try_state::<TalkItem>() {
        let _ = item.0.set_text(talk_label(&state));
    }
    View {
        page: state.shown_page(),
        bots: state
            .sidebar_order()
            .into_iter()
            .map(|bot| bot_view(&state, bot))
            .collect(),
        harnesses: harness::list(),
        models: Engine::models_installed(&models_dir()),
        voice: !state.voice.is_empty(),
        lines: shared.lines.lock().unwrap().clone(),
        history: shared.history.lock().unwrap().all().clone(),
        listening: shared.listening.load(Ordering::Relaxed),
    }
}

#[tauri::command]
fn open_page(bot: String) -> CommandResult<()> {
    let path = state_path();
    let mut state = State::load(&path).map_err(|e| e.to_string())?;
    if let Ok(shown) = state.bot_mut(&bot) {
        shown.unread = false;
    }
    state.page = Some(bot);
    state.save(&path).map_err(|e| e.to_string())
}

/// Adds a bot with no wake word yet and opens its page. The window then asks the person to teach the wake name.
#[tauri::command]
fn add_bot(app: AppHandle, name: String, harness: String) -> CommandResult<String> {
    let mut id = String::new();
    change_state(&app, |state| {
        id = state.add_bot(&name, &harness)?;
        state.page = Some(id.clone());
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    Ok(id)
}

#[tauri::command]
fn set_harness(app: AppHandle, bot: String, harness: String) -> CommandResult<()> {
    change_state(&app, |state| state.set_harness(&bot, &harness)).map_err(|e| e.to_string())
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
    change_state(&app, |state| {
        state.bot_mut(&bot)?.hidden = false;
        if let Some(old) = state.primary.replace(bot.clone()).filter(|old| *old != bot)
            && let Ok(old) = state.bot_mut(&old)
        {
            old.pinned = true;
        }
        Ok(())
    })
    .map_err(|e| e.to_string())
}

/// Deletes a bot: its wake word, avatar, and chat.
#[tauri::command]
fn delete_bot(app: AppHandle, bot: String) -> CommandResult<()> {
    change_state(&app, |state| {
        if state.primary.as_deref() == Some(bot.as_str()) {
            return Err("Replace the primary bot before you delete it".into());
        }
        state.remove_bot(&bot).map(drop)
    })
    .map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(avatar_path(&bot));
    app.state::<Shared>().history.lock().unwrap().remove(&bot);
    let _ = app.emit(CHANGED, ());
    Ok(())
}

#[tauri::command]
async fn teach_wake_name(app: AppHandle, bot: String, name: String) -> CommandResult<String> {
    blocking(move || teach(&app, &bot, &name)).await
}

#[tauri::command]
fn stop_teaching(shared: tauri::State<Shared>) {
    // Dropping the sender ends the recording with "Cancelled".
    *shared.training.lock().unwrap() = None;
}

#[tauri::command]
fn set_avatar(app: AppHandle, bot: String, png: String) -> CommandResult<()> {
    use base64::Engine as _;
    let bytes = base64::prelude::BASE64_STANDARD
        .decode(png)
        .map_err(|e| e.to_string())?;
    if !bytes.starts_with(PNG_START) || bytes.len() > IMAGE_LIMIT {
        return Err("Use a PNG image under 2 MB".into());
    }
    let save = || -> Result<()> {
        std::fs::create_dir_all(avatars_dir())?;
        std::fs::write(avatar_path(&bot), &bytes)?;
        change_bot(&app, &bot, |b| b.avatar = Some(state::now()))
    };
    save().map_err(|e| e.to_string())
}

#[tauri::command]
fn remove_avatar(app: AppHandle, bot: String) -> CommandResult<()> {
    let _ = std::fs::remove_file(avatar_path(&bot));
    change_bot(&app, &bot, |b| b.avatar = None).map_err(|e| e.to_string())
}

/// The avatar as a data URL, because the page loads only local images.
#[tauri::command]
fn avatar(bot: String) -> CommandResult<String> {
    use base64::Engine as _;
    let bytes = std::fs::read(avatar_path(&bot)).map_err(|e| e.to_string())?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::prelude::BASE64_STANDARD.encode(bytes)
    ))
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
    let text = app
        .state::<Shared>()
        .history
        .lock()
        .unwrap()
        .transcript(&bot, &bot_name(&bot))
        .ok_or("This chat is empty")?;
    app.clipboard().write_text(text).map_err(|e| e.to_string())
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
    if !settings::SPEEDS.contains(&speed) {
        return Err("Use a speed from 0.5x to 2x".into());
    }
    let mut name = String::new();
    change_bot(&app, &bot, |b| {
        b.voice = voice.clone();
        b.speed = Some(speed);
        name = b.name.clone();
    })
    .map_err(|e| e.to_string())?;
    platform::speak(&format!("Hi, I am {name}."), voice.as_deref(), speed)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn settings() -> Settings {
    settings::load()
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
    let old = settings::load();
    settings::save(&settings).map_err(|e| e.to_string())?;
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
    let _ = app.emit(CHANGED, ());
}

#[tauri::command]
fn open_link(name: String) -> CommandResult<()> {
    let (_, url) = LINKS
        .iter()
        .find(|(n, _)| *n == name)
        .ok_or("Crewdy has no such link")?;
    platform::open(url).map_err(|e| e.to_string())
}

/// A link in a bot reply. Only a web link opens, so a reply cannot start a file or an app.
#[tauri::command]
fn open_url(url: String) -> CommandResult<()> {
    let web = url.starts_with("https://") || url.starts_with("http://");
    if !web || url.len() > 2048 || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Crewdy opens only web links".into());
    }
    platform::open(&url).map_err(|e| e.to_string())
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
        let state = State::load(&state_path())?;
        Ok(speak_as(state.bot(&bot), &text)?)
    })
    .await
}

#[tauri::command]
fn about(app: AppHandle) -> About {
    About {
        version: app.package_info().version.to_string(),
        data_folder: data_dir().display().to_string(),
    }
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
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
            let _ = app.emit_to(WINDOW, MENU, id);
        }
    });
    Ok(())
}

fn tray(handle: &AppHandle) -> Result<()> {
    let lines = [
        "Starting",
        "No prompts yet",
        "No replies yet",
        "No prompts this week",
    ];
    *handle.state::<Shared>().lines.lock().unwrap() = lines.map(String::from);
    let lines = lines
        .map(|text| MenuItem::new(handle, text, false, None::<&str>))
        .into_iter()
        .collect::<tauri::Result<Vec<_>>>()?;
    let item = |id: &str, text: &str| MenuItem::with_id(handle, id, text, true, None::<&str>);
    let talk = item(
        "talk",
        &talk_label(&State::load(&state_path()).unwrap_or_default()),
    )?;
    let listen_toggle = item("listen", listen_label(settings::load().listening))?;
    let menu = Menu::new(handle)?;
    for line in &lines {
        menu.append(line)?;
    }
    menu.append_items(&[
        &PredefinedMenuItem::separator(handle)?,
        &item("open", "Open Crewdy")?,
        &talk,
        &listen_toggle,
        &PredefinedMenuItem::separator(handle)?,
        &item("quit", "Quit Crewdy")?,
    ])?;
    handle.manage(ListenItem(listen_toggle));
    handle.manage(TalkItem(talk));
    handle.manage(MenuLines(
        lines.try_into().map_err(|_| "the menu needs 4 lines")?,
    ));
    TrayIconBuilder::with_id(TRAY)
        .icon(tauri::image::Image::from_bytes(include_bytes!(
            "../icons/tray.png"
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
                let mut settings = settings::load();
                settings.listening = !settings.listening;
                match set_settings(app.clone(), settings) {
                    Ok(()) => {
                        let _ = app.emit(CHANGED, ());
                    }
                    Err(error) => show(app, STATUS, error),
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .build(handle)?;
    Ok(())
}

fn start(app: &mut tauri::App) -> Result<()> {
    let handle = app.handle().clone();
    tray(&handle)?;
    let listener = handle.clone();
    thread::spawn(move || {
        if let Err(error) = listen(&listener) {
            show(&listener, STATUS, error.to_string());
        }
    });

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
    apply_settings(&handle, &settings::load());
    show_window(&handle);
    Ok(())
}

fn run_app() -> Result<()> {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(Shared {
            lines: Mutex::default(),
            history: Mutex::new(History::load(&history_path())),
            voices: OnceLock::new(),
            training: Mutex::default(),
            rate: OnceLock::new(),
            listening: AtomicBool::new(settings::load().listening),
            dictate: Mutex::default(),
            task: AtomicBool::new(false),
        })
        // A new command must go in this list, and the frontend can call nothing else.
        .invoke_handler(tauri::generate_handler![
            view,
            open_page,
            add_bot,
            set_harness,
            set_pinned,
            set_hidden,
            set_unread,
            set_primary,
            delete_bot,
            teach_wake_name,
            stop_teaching,
            set_avatar,
            remove_avatar,
            avatar,
            send_prompt,
            dictate,
            copy_chat,
            voices,
            set_voice,
            settings,
            set_settings,
            clear_history,
            open_link,
            open_url,
            copy_text,
            speak_text,
            about,
            quit_app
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
    app.run(|_app, _event| {
        #[cfg(target_os = "macos")]
        if let RunEvent::Reopen { .. } = _event {
            show_window(_app);
        }
    });
    Ok(())
}

fn main() -> Result<()> {
    crewdy_core::move_old_data()?;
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
        let id = state.add_bot("Nova", harness::DEFAULT).unwrap();
        state.primary = Some(id);
        assert_eq!(talk_label(&state), "Talk to Nova");
    }

    #[test]
    fn a_bot_view_names_its_harness_and_wake_word() {
        let mut state = State::default();
        let id = state.add_bot("Nova", harness::DEFAULT).unwrap();
        let view = bot_view(&state, state.bot(&id).unwrap());
        assert_eq!((view.harness_name.as_str(), view.has_word), ("No agent yet", false));
        assert_eq!(view.name_problem, None);
    }
}
