//! The Crewdy desktop app: a Tauri shell around crewdy-core. Keep this crate thin. The commands live in
//! `crewdy_core::api`, and the window reaches them through the server in crates/server, the same way a browser
//! and the tests do. This crate adds only what needs Tauri: the window, the tray, the menu, and the clipboard.

mod desk;
#[cfg(target_os = "macos")]
mod mac;

use crate::desk::{Desk, QUICK};
use crewdy_core::api::{self, Crewdy, Host, STATUS};
use crewdy_core::platform::{self, Sound};
use crewdy_core::speech::{Engine, SENTENCE};
use crewdy_core::state::State;
use crewdy_core::{DATA_DIR_VAR, Result, data_dir, models_dir, settings, state_path};
#[cfg(target_os = "macos")]
use crewdy_protocol::MENU;
use crewdy_protocol::{LINES, Settings};
use crewdy_server::{Events, Options};
use serde_json::{Value, json};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_clipboard_manager::ClipboardExt;

const TAKES: usize = api::TAKES;
const TAKE_SECONDS: usize = api::TAKE_SECONDS;
const MENU_TEXT_LIMIT: usize = 90;
const WINDOW: &str = "main";
const TRAY: &str = "main";

struct MenuLines([MenuItem<tauri::Wry>; LINES]);

/// The menu bar item that pauses or resumes listening. Its text follows the setting.
struct ListenItem(MenuItem<tauri::Wry>);

/// The menu bar item that talks to the primary bot. It names the bot, so the person knows who hears them.
struct TalkItem(MenuItem<tauri::Wry>);

/// What the desktop app does for crewdy-core.
struct AppHost {
    app: AppHandle,
    events: Events,
}

impl Host for AppHost {
    fn emit(&self, event: &str, payload: Value) {
        self.events.send(event, payload);
    }

    fn copy(&self, text: String) -> Result<()> {
        Ok(self.app.clipboard().write_text(text)?)
    }

    fn quit(&self) {
        self.app.exit(0);
    }

    fn version(&self) -> String {
        self.app.package_info().version.to_string()
    }

    fn line_changed(&self, line: usize, text: &str) {
        let short: String = text.chars().take(MENU_TEXT_LIMIT).collect();
        if let Some(lines) = self.app.try_state::<MenuLines>() {
            let _ = lines.0[line].set_text(&short);
        }
    }

    fn view_read(&self, state: &State, needs: usize) {
        if let Some(tray) = self.app.tray_by_id(TRAY) {
            // The menu bar shows how much waits for the person.
            let _ = tray.set_title((needs > 0).then(|| needs.to_string()));
        }
        if let Some(item) = self.app.try_state::<TalkItem>() {
            let _ = item.0.set_text(api::talk_label(state));
        }
    }

    fn settings_changed(&self, settings: &Settings) {
        if let Some(item) = self.app.try_state::<ListenItem>() {
            let _ = item.0.set_text(api::listen_label(settings.listening));
        }
        if let Some(tray) = self.app.tray_by_id(TRAY) {
            let _ = tray.set_visible(settings.menu_bar);
        }
        for window in [WINDOW, QUICK].iter().filter_map(|label| self.app.get_webview_window(label)) {
            let _ = window.set_theme(desk::theme(settings));
        }
        #[cfg(target_os = "macos")]
        if let Some(desk) = self.app.try_state::<Desk>() {
            desk.apply(&self.app, settings);
        }
    }

    fn page_in_view(&self) -> bool {
        desk::page_in_view(&self.app)
    }

    fn pick_screen(&self) -> Result<Option<Vec<u8>>> {
        desk::pick_screen(&self.app)
    }

    fn show_app(&self) {
        desk::close_quick(&self.app);
        show_window(&self.app);
    }

    fn hide_quick(&self) {
        desk::hide_quick(&self.app);
    }

    #[cfg(target_os = "macos")]
    fn has_desk(&self) -> bool {
        true
    }

    #[cfg(target_os = "macos")]
    fn can_type(&self) -> bool {
        mac::can_type(false)
    }

    #[cfg(target_os = "macos")]
    fn ask_to_type(&self) {
        mac::can_type(true);
    }

    #[cfg(target_os = "macos")]
    fn in_password_box(&self) -> bool {
        mac::in_password_box()
    }

    #[cfg(target_os = "macos")]
    fn type_text(&self, text: &str) -> Result<()> {
        Ok(mac::type_text(text)?)
    }

    #[cfg(target_os = "macos")]
    fn island_shape(&self, width: f64, height: f64) {
        if let Some(desk) = self.app.try_state::<Desk>() {
            desk.set_shape(width, height);
        }
    }
}

/// What the test server does for crewdy-core: no sound, no speech, no login item, and links only in the log.
struct TestHost {
    events: Events,
    clipboard: Mutex<String>,
}

impl Host for TestHost {
    fn emit(&self, event: &str, payload: Value) {
        self.events.send(event, payload);
    }

    fn copy(&self, text: String) -> Result<()> {
        eprintln!("clipboard: {} characters", text.chars().count());
        *self.clipboard.lock().unwrap() = text;
        Ok(())
    }

    fn quit(&self) {
        eprintln!("quit: ignored in test mode");
    }

    fn version(&self) -> String {
        env!("CARGO_PKG_VERSION").into()
    }

    fn play(&self, _sound: Sound) {}

    fn speak(&self, _text: &str, _voice: Option<&str>, _speed: f32, _changed: Box<dyn Fn() + Send>) -> std::io::Result<()> {
        Ok(())
    }

    fn voices(&self) -> Vec<String> {
        vec!["Daniel".into(), "Samantha".into()]
    }

    fn check_microphone(&self) -> Result<()> {
        Err("Test mode has no microphone".into())
    }

    fn screen_locked(&self) -> bool {
        false
    }

    fn notify(&self, title: &str, text: &str) {
        eprintln!("notification: {title}: {text}");
    }

    fn export_folder(&self) -> PathBuf {
        data_dir().join("exports")
    }

    fn open(&self, url: &str) -> std::io::Result<()> {
        eprintln!("open: {url}");
        Ok(())
    }

    fn show_in_folder(&self, path: &Path) -> std::io::Result<()> {
        eprintln!("show in folder: {}", path.display());
        Ok(())
    }

    fn pick_folder(&self) -> Result<Option<String>> {
        Err("Test mode has no folder window".into())
    }

    fn set_launch_at_login(&self, on: bool) -> std::io::Result<()> {
        eprintln!("launch at login: {on}");
        Ok(())
    }

    fn opens_local_pages(&self) -> bool {
        true
    }

    fn has_desk(&self) -> bool {
        true
    }

    /// The icon of Crewdy stands for the part that the person picked.
    fn pick_screen(&self) -> Result<Option<Vec<u8>>> {
        Ok(Some(include_bytes!("../icons/icon.png").to_vec()))
    }

    fn show_app(&self) {
        eprintln!("show the main window");
    }

    /// The tests start a Telegram of their own.
    fn telegram(&self) -> String {
        std::env::var("CREWDY_TEST_TELEGRAM").unwrap_or_else(|_| "http://127.0.0.1:1".into())
    }
}

/// Teaches a wake word from the command line: `crewdy add <name>`.
fn add_word(name: &str) -> Result<()> {
    let engine = Engine::load(&models_dir())?;
    let (_stream, mic, rate) = platform::open_mic()?;
    let record = |seconds: usize| -> Result<Vec<f32>> {
        platform::play(Sound::Take);
        while mic.try_recv().is_ok() {}
        let mut audio = Vec::new();
        while audio.len() < rate as usize * seconds {
            audio.extend(mic.recv()?);
        }
        Ok(audio)
    };
    let mut takes = Vec::new();
    for take in 1..=TAKES {
        println!("Say \"{name}\" now ({take}/{TAKES})");
        takes.push(record(TAKE_SECONDS)?);
    }
    let word = engine.enroll(name, &takes, rate)?;
    let mut state = State::load(&state_path())?;
    println!("{} is live, with limit {}", word.name, word.threshold);
    state.add_word(word, engine.embedding(rate, &takes.concat())?, engine.voice_model);
    state.save(&state_path())?;
    if state.sentence.is_empty() {
        println!("Read this aloud: {SENTENCE}");
        state.set_sentence(engine.read_sentence(rate, &record(api::SENTENCE_SECONDS)?)?, engine.voice_model)?;
    }
    state.save(&state_path())
}

/// `crewdy serve --test`: the server with no window, a temp data folder, and the stub harness, for Playwright
/// and agents. It prints the page address with the token, then runs until it is stopped.
fn serve(args: &[String]) -> Result<()> {
    let mut port = 0;
    let mut site = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../frontend/src"));
    let mut test = false;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--test" => test = true,
            "--port" => port = rest.next().ok_or("--port needs a number")?.parse()?,
            "--site" => site = rest.next().ok_or("--site needs a folder")?.into(),
            _ => return Err(format!("unknown option {arg}").into()),
        }
    }
    if !test {
        return Err("crewdy serve runs only with --test for now, on a temp data folder".into());
    }
    let data = std::env::temp_dir().join(format!("crewdy-test-{}-{}", std::process::id(), crewdy_core::state::now()));
    // A new folder that only this user can read. It fails if the folder is there already.
    let mut folder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
    folder.create(&data)?;
    // SAFETY: main calls this before it starts any thread, so nothing reads the environment at the same time.
    unsafe { std::env::set_var(DATA_DIR_VAR, &data) };
    let events = Events::default();
    let host = TestHost { events: events.clone(), clipboard: Mutex::default() };
    let crewdy = Crewdy::start(Box::new(host))?;
    // Test mode has no microphone, so wake names start paused, in the settings file of the temp folder too.
    let paused = Settings { listening: false, ..settings::load() };
    settings::save(&paused)?;
    crewdy.apply_settings(&paused);
    crewdy.show(STATUS, "Test mode: no microphone".into());
    let server = crewdy_server::start(crewdy, events, Options { port, site: Some(site.canonicalize()?), log: true })?;
    println!("Crewdy test server");
    println!("Page: {}", server.page_url());
    println!("Data: {}", data.display());
    loop {
        thread::park();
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
const REPORT: (&str, &str) = ("feedback", "Report a Problem…");

#[cfg(target_os = "macos")]
fn app_menu(app: &AppHandle, events: Events) -> Result<()> {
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
        if let Some(help) = kind.as_submenu()
            && help.text()? == "Help"
        {
            help.append(&MenuItem::with_id(app, REPORT.0, REPORT.1, true, None::<&str>)?)?;
        }
    }
    app.set_menu(menu)?;
    app.on_menu_event(move |_app, event| {
        let id = event.id().as_ref();
        if id == REPORT.0 || VIEW_COMMANDS.iter().any(|(command, ..)| *command == id) {
            events.send(MENU, json!(id));
        }
    });
    Ok(())
}

fn tray(handle: &AppHandle, crewdy: &'static Crewdy) -> Result<()> {
    let lines = crewdy
        .lines()
        .map(|text| MenuItem::new(handle, text, false, None::<&str>))
        .into_iter()
        .collect::<tauri::Result<Vec<_>>>()?;
    let item = |id: &str, text: &str| MenuItem::with_id(handle, id, text, true, None::<&str>);
    let talk = item(
        "talk",
        &api::talk_label(&State::load(&state_path()).unwrap_or_default()),
    )?;
    let listen_toggle = item("listen", api::listen_label(crewdy.listening()))?;
    let menu = Menu::new(handle)?;
    for line in &lines {
        menu.append(line)?;
    }
    menu.append_items(&[
        &PredefinedMenuItem::separator(handle)?,
        &item("open", "Open Crewdy")?,
        &item(QUICK, "Quick Chat")?,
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
    // macOS tints a template icon to match a light or dark menu bar. Linux shows the picture as it is.
    let mac = cfg!(target_os = "macos");
    let icon: &[u8] = if mac { include_bytes!("../icons/tray.png") } else { include_bytes!("../icons/icon.png") };
    TrayIconBuilder::with_id(TRAY)
        .icon(tauri::image::Image::from_bytes(icon)?)
        .icon_as_template(mac)
        .tooltip("Crewdy")
        .menu(&menu)
        // On macOS a click opens the quick chat, and a right click opens the menu. Linux sends no clicks.
        .show_menu_on_left_click(!mac)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                desk::toggle_quick(tray.app_handle());
            }
        })
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "open" => show_window(app),
            QUICK => desk::toggle_quick(app),
            "talk" => {
                if !crewdy.talk() {
                    show_window(app);
                }
            }
            "listen" => {
                if let Err(error) = crewdy.toggle_listening() {
                    crewdy.show(STATUS, error.to_string());
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .build(handle)?;
    Ok(())
}

fn start(app: &mut tauri::App, starts: Option<UnixListener>, quick: bool) -> Result<()> {
    let handle = app.handle().clone();
    let events = Events::default();
    let host = AppHost { app: handle.clone(), events: events.clone() };
    let crewdy = Crewdy::start(Box::new(host))?;
    handle.manage(crewdy);
    // CREWDY_LOG=1 writes each request to stderr, to debug the app from a terminal.
    let log = std::env::var_os("CREWDY_LOG").is_some();
    let server = crewdy_server::start(crewdy, events.clone(), Options { port: 0, site: None, log })?;
    tray(&handle, crewdy)?;
    thread::spawn(move || {
        if let Err(error) = crewdy.listen() {
            crewdy.show(STATUS, error.to_string());
        }
    });

    #[cfg(target_os = "macos")]
    app_menu(&handle, events.clone())?;

    // Crewdy opens on the primary bot, as a messages app opens on its main chat.
    let path = state_path();
    if let Ok(mut state) = State::load(&path)
        && state.primary.is_some()
        && state.page != state.primary
    {
        state.page = state.primary.clone();
        state.save(&path)?;
    }
    // The page reads the server address and token from here. Tauri adds this script before the page's own
    // scripts, and the page's policy does not apply to it.
    let connect = format!(
        "window.__CREWDY__ = Object.freeze({});",
        json!({ "socket": server.socket_url(), "token": server.token })
    );
    let window = WebviewWindowBuilder::new(&handle, WINDOW, WebviewUrl::App("index.html".into()))
        .title("Crewdy")
        .initialization_script(&connect)
        // With this handler of Tauri on, a dropped file never reaches the page.
        .disable_drag_drop_handler()
        // The script above gives the token to each page that opens here, so only the own page can open. A file that the
        // person drops can be a page too.
        .on_navigation(desk::is_own_page)
        .inner_size(1180.0, 720.0)
        .min_inner_size(820.0, 520.0);
    // On macOS the page draws its own top bar under the window buttons.
    #[cfg(target_os = "macos")]
    let window = window
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true)
        .traffic_light_position(tauri::LogicalPosition::new(16.0, 19.0));
    window.build()?;
    handle.manage(Desk::new(crewdy, events, connect));
    #[cfg(target_os = "macos")]
    desk::watch(&handle);
    crewdy.apply_settings(&settings::load());
    if quick { desk::toggle_quick(&handle) } else { show_window(&handle) }
    if let Some(starts) = starts {
        thread::spawn(move || {
            while let Ok((other, _)) = starts.accept() {
                if platform::wants_quick(other) { desk::toggle_quick(&handle) } else { show_window(&handle) }
            }
        });
    }
    Ok(())
}

/// True when the person can open a hidden window again: from the Dock, or from a tray icon that shows.
fn can_come_back() -> bool {
    cfg!(target_os = "macos") || (settings::load().menu_bar && !platform::is_gnome())
}

/// Runs the app. When Crewdy runs already, that one shows its window or the quick chat, and this one ends.
fn run_app(quick: bool) -> Result<()> {
    std::fs::create_dir_all(data_dir())?;
    let starts = match platform::claim(&data_dir().join("crewdy.sock"), quick) {
        Ok(None) => return Ok(()),
        Ok(starts) => starts,
        Err(error) => {
            eprintln!("Crewdy cannot see whether it runs already: {error}");
            None
        }
    };
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_clipboard_manager::init())
        // The page calls no Tauri command. It sends every command over the server's WebSocket.
        .setup(move |app| start(app, starts, quick).map_err(|error| error as Box<dyn std::error::Error>))
        .on_window_event(|window, event| {
            // Closing the window keeps Crewdy listening in the menu bar.
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    let _ = if can_come_back() || window.label() == QUICK { window.hide() } else { window.minimize() };
                }
                WindowEvent::Focused(false) if window.label() == QUICK => desk::left_quick(window.app_handle()),
                _ => {}
            }
        })
        .build(tauri::generate_context!())?;
    app.run(|app, event| match event {
        RunEvent::Exit => {
            if let Some(crewdy) = app.try_state::<&'static Crewdy>() {
                crewdy.stop_all();
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show_window(app),
        _ => {}
    });
    Ok(())
}

fn start_app(quick: bool) -> Result<()> {
    crewdy_core::move_old_data()?;
    crewdy_core::watch_crashes();
    run_app(quick)
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((command, rest)) if command == "serve" => serve(rest),
        Some((command, [])) if command == "fetch-models" => crewdy_core::models::fetch_in_terminal(),
        Some((command, [])) if command == "mcp" => crewdy_core::outside::pass_on(),
        Some((command, [])) if command == "quick" => start_app(true),
        None => start_app(false),
        Some((command, name)) if command == "add" && !name.is_empty() => {
            crewdy_core::move_old_data()?;
            add_word(&name.join(" "))
        }
        _ => Err("usage: crewdy [quick | add <name> | fetch-models | mcp | serve --test [--port <port>] [--site <folder>]]".into()),
    }
}
