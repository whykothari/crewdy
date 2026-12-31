//! The windows beside the main one: the quick chat, which opens from any app, and the island at the notch. On macOS it also
//! watches the keys and the mouse for them.

#[cfg(target_os = "macos")]
use crate::mac;
use crate::{TRAY, WINDOW};
use crewdy_core::api::Crewdy;
#[cfg(target_os = "macos")]
use crewdy_core::{desk::HOLD_SECONDS, platform};
use crewdy_core::{Result, settings};
use crewdy_protocol::Settings;
#[cfg(target_os = "macos")]
use crewdy_protocol::{ISLAND as MOVED, Island};
use crewdy_server::Events;
#[cfg(target_os = "macos")]
use serde_json::json;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, PhysicalPosition, Rect, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub const QUICK: &str = "quick";
#[cfg(target_os = "macos")]
const ISLAND: &str = "island";
const QUICK_SIZE: (f64, f64) = (400.0, 580.0);
/// The space between the menu bar and the quick chat, in points.
const GAP: f64 = 6.0;
/// A click on the menu bar icon first takes the focus from the quick chat, which hides it. The same click must not show it again.
const SAME_CLICK: Duration = Duration::from_millis(300);
/// Windows leave the screen in this time, before the person picks a part of it.
const HIDE_WAIT: Duration = Duration::from_millis(250);

pub struct Desk {
    crewdy: &'static Crewdy,
    #[cfg_attr(not(target_os = "macos"), expect(dead_code, reason = "only the island sends events"))]
    events: Events,
    /// The script that gives a page the server address and the token.
    connect: String,
    /// The person picks a part of the screen, so the windows stay hidden.
    picks: AtomicBool,
    hidden: Mutex<Option<Instant>>,
    /// The app that was in front before the quick chat. It gets the keys back.
    #[cfg(target_os = "macos")]
    before: std::sync::atomic::AtomicI32,
    #[cfg(target_os = "macos")]
    mac: MacDesk,
}

#[cfg(target_os = "macos")]
#[derive(Default)]
struct MacDesk {
    keys: Mutex<mac::HotKeys>,
    hold: Mutex<Option<u16>>,
    island: AtomicBool,
    /// The width and the height of the part of the island that shows.
    shape: Mutex<(f64, f64)>,
}

impl Desk {
    pub fn new(crewdy: &'static Crewdy, events: Events, connect: String) -> Self {
        Self {
            crewdy, events, connect, picks: AtomicBool::new(false), hidden: Mutex::default(),
            #[cfg(target_os = "macos")]
            before: Default::default(),
            #[cfg(target_os = "macos")]
            mac: MacDesk::default(),
        }
    }
}

fn sees(window: &WebviewWindow) -> bool {
    window.is_visible().unwrap_or(false) && window.is_focused().unwrap_or(false)
}

/// True when the person looks at the chat, in the main window or in the quick chat.
pub fn page_in_view(app: &AppHandle) -> bool {
    [WINDOW, QUICK].iter().any(|label| app.get_webview_window(label).is_some_and(|window| sees(&window)))
}

/// Shows the quick chat under the menu bar icon, or hides it when it shows.
pub fn toggle_quick(app: &AppHandle) {
    let Some(desk) = app.try_state::<Desk>() else { return };
    let same_click = desk.hidden.lock().unwrap().take().is_some_and(|time| time.elapsed() < SAME_CLICK);
    let shows = app.get_webview_window(QUICK).is_some_and(|window| window.is_visible().unwrap_or(false));
    if shows {
        hide_quick(app);
    } else if !same_click && let Err(error) = show_quick(app, &desk) {
        eprintln!("quick chat: {error}");
    }
}

/// Hides the quick chat, and the app from before gets the keys back.
pub fn hide_quick(app: &AppHandle) {
    close_quick(app);
    #[cfg(target_os = "macos")]
    if let Some(desk) = app.try_state::<Desk>() {
        mac::to_front(desk.before.swap(0, Ordering::Relaxed));
    }
}

/// Hides the quick chat, and Crewdy or the app that the person clicked keeps the keys.
pub fn close_quick(app: &AppHandle) {
    let Some(window) = app.get_webview_window(QUICK) else { return };
    let _ = window.hide();
    if let Some(desk) = app.try_state::<Desk>() {
        *desk.hidden.lock().unwrap() = Some(Instant::now());
        desk.crewdy.drop_picture();
    }
}

/// The quick chat goes when the person clicks somewhere else, but it comes back after a picture of the screen.
pub fn left_quick(app: &AppHandle) {
    if app.try_state::<Desk>().is_some_and(|desk| !desk.picks.load(Ordering::Relaxed)) {
        close_quick(app);
    }
}

fn show_quick(app: &AppHandle, desk: &Desk) -> Result<()> {
    #[cfg(target_os = "macos")]
    desk.before.store(mac::front_app(), Ordering::Relaxed);
    let window = match app.get_webview_window(QUICK) {
        Some(window) => window,
        None => make_quick(app, desk)?,
    };
    if let Some(place) = under_icon(app, &window)? {
        window.set_position(place)?;
    } else {
        window.center()?;
    }
    window.show()?;
    Ok(window.set_focus()?)
}

/// A link or a dropped file must not take the page away, because the window would then show that page with no way back.
pub fn is_own_page(url: &Url) -> bool {
    url.scheme() == "tauri"
}

fn make_quick(app: &AppHandle, desk: &Desk) -> Result<WebviewWindow> {
    let window = WebviewWindowBuilder::new(app, QUICK, WebviewUrl::App("index.html?quick".into()))
        .title("Crewdy Quick Chat")
        .initialization_script(&desk.connect)
        .disable_drag_drop_handler()
        .on_navigation(is_own_page)
        .inner_size(QUICK_SIZE.0, QUICK_SIZE.1)
        .resizable(false)
        .minimizable(false)
        .maximizable(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .visible(false);
    // A window with a title bar has the round corners and the shadow of the system. The page covers the bar, and the buttons
    // go out of the window.
    #[cfg(target_os = "macos")]
    let window = window
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true)
        .traffic_light_position(tauri::LogicalPosition::new(-80.0, 19.0));
    let window = window.build()?;
    window.set_theme(theme(&settings::load()))?;
    Ok(window)
}

/// The place of a window with its middle under the menu bar icon, inside the screen. None with no icon.
fn under_icon(app: &AppHandle, window: &WebviewWindow) -> Result<Option<PhysicalPosition<f64>>> {
    let Some(Rect { position, size }) = app.tray_by_id(TRAY).and_then(|tray| tray.rect().ok().flatten()) else {
        return Ok(None);
    };
    let (at, size) = (position.to_physical::<f64>(1.0), size.to_physical::<f64>(1.0));
    let Some(monitor) = app.monitor_from_point(at.x, at.y)? else {
        return Ok(None);
    };
    // A tray at the bottom of the screen has no room under it.
    let top = f64::from(monitor.position().y);
    if size.height <= 0.0 || at.y - top > f64::from(monitor.size().height) / 2.0 {
        return Ok(None);
    }
    let (scale, left) = (monitor.scale_factor(), f64::from(monitor.position().x));
    let width = window.outer_size()?.width as f64;
    let right = left + f64::from(monitor.size().width) - width - GAP * scale;
    let x = (at.x + (size.width - width) / 2.0).min(right).max(left + GAP * scale);
    Ok(Some(PhysicalPosition::new(x, at.y + size.height + GAP * scale)))
}

/// A picture of the part of the screen that the person picks. The windows of Crewdy are not in the way.
pub fn pick_screen(app: &AppHandle) -> Result<Option<Vec<u8>>> {
    let desk = app.try_state::<Desk>().ok_or("Crewdy starts")?;
    #[cfg(target_os = "macos")]
    if !mac::can_see_screen() {
        return Err("Allow Crewdy in System Settings, Privacy & Security, Screen & System Audio Recording. Then open Crewdy again.".into());
    }
    if desk.picks.swap(true, Ordering::Relaxed) {
        return Err("You pick a part of the screen already".into());
    }
    let windows: Vec<WebviewWindow> = [WINDOW, QUICK].iter().filter_map(|label| app.get_webview_window(label)).collect();
    let shown: Vec<(WebviewWindow, bool)> =
        windows.into_iter().filter(|window| window.is_visible().unwrap_or(false)).map(|window| { let front = sees(&window); (window, front) }).collect();
    for (window, _) in &shown {
        let _ = window.hide();
    }
    thread::sleep(HIDE_WAIT);
    let png = crewdy_core::platform::pick_screen();
    for (window, _) in &shown {
        let _ = window.show();
    }
    if let Some((window, _)) = shown.iter().find(|(_, front)| *front) {
        let _ = window.set_focus();
    }
    desk.picks.store(false, Ordering::Relaxed);
    png
}

/// The person picks a part of the screen first, and then writes about it in the quick chat.
#[cfg(target_os = "macos")]
fn ask_about_screen(app: AppHandle) {
    thread::spawn(move || {
        let desk = app.state::<Desk>();
        match desk.crewdy.keep_picture() {
            Ok(false) => {}
            Ok(true) => {
                if let Err(error) = show_quick(&app, &desk) {
                    eprintln!("quick chat: {error}");
                }
            }
            Err(error) => platform::notify("Crewdy", &error.to_string()),
        }
    });
}

pub fn theme(settings: &Settings) -> Option<tauri::Theme> {
    match settings.appearance.as_str() {
        "light" => Some(tauri::Theme::Light),
        "dark" => Some(tauri::Theme::Dark),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
impl Desk {
    /// Puts the settings of the keys and the island in force.
    pub fn apply(&self, app: &AppHandle, settings: &Settings) {
        *self.mac.hold.lock().unwrap() = mac::hold_key(&settings.hold_key);
        self.mac.island.store(settings.island, Ordering::Relaxed);
        let (handle, keys) = (app.clone(), settings.quick_keys.clone());
        let _ = app.run_on_main_thread(move || {
            let desk = handle.state::<Desk>();
            if !desk.mac.keys.lock().unwrap().take(&keys) {
                platform::notify("Crewdy", "Another app uses the keys of the quick chat. Pick other ones in Settings, Desktop.");
            }
        });
    }

    pub fn set_shape(&self, width: f64, height: f64) {
        *self.mac.shape.lock().unwrap() = (width.clamp(0.0, ISLAND_SIZE.0), height.clamp(0.0, ISLAND_SIZE.1));
    }
}

/// How often Crewdy looks at the held key, at the mouse, and at the screens.
#[cfg(target_os = "macos")]
const KEY_TICK: Duration = Duration::from_millis(30);
#[cfg(target_os = "macos")]
const MOUSE_TICK: Duration = Duration::from_millis(90);
/// With no key to hold and no island to show, there is little to look at.
#[cfg(target_os = "macos")]
const IDLE_TICK: Duration = Duration::from_millis(400);
#[cfg(target_os = "macos")]
const SCREEN_TICK: Duration = Duration::from_secs(2);
/// The window of the island. Only the part that the page draws takes the mouse.
#[cfg(target_os = "macos")]
const ISLAND_SIZE: (f64, f64) = (460.0, 480.0);
/// The mouse can go this far out before the island closes, in points.
#[cfg(target_os = "macos")]
const EDGE: f64 = 10.0;

/// Starts to watch the keys and the mouse. Call it once, on the main thread.
#[cfg(target_os = "macos")]
pub fn watch(app: &AppHandle) {
    let handle = app.clone();
    mac::on_hot_key(move |key| match key {
        mac::HotKey::Chat => toggle_quick(&handle),
        mac::HotKey::Screen => ask_about_screen(handle.clone()),
    });
    let app = app.clone();
    thread::spawn(move || {
        let desk = app.state::<Desk>();
        let (mut hold, mut island, mut looked) = (HoldKey::default(), Watched::default(), None::<Instant>);
        loop {
            let key = *desk.mac.hold.lock().unwrap();
            let step = match key {
                Some(key) => hold.step(mac::is_down(key), mac::other_modifier(key), mac::presses(), Instant::now()),
                None => hold.stop(),
            };
            match step {
                Some(Step::Start) => desk.crewdy.start_hold(),
                Some(Step::End) => desk.crewdy.end_hold(false),
                Some(Step::Cancel) => desk.crewdy.end_hold(true),
                None => {}
            }
            if looked.is_none_or(|time| time.elapsed() >= SCREEN_TICK) {
                looked = Some(Instant::now());
                place_island(&app);
            }
            island.follow(&app, &desk);
            let shows = desk.mac.shape.lock().unwrap().1 > 0.0;
            thread::sleep(if key.is_some() { KEY_TICK } else if shows { MOUSE_TICK } else { IDLE_TICK });
        }
    });
}

#[cfg(target_os = "macos")]
static SCREEN: Mutex<Option<mac::Screen>> = Mutex::new(None);

/// Makes the window of the island, moves it to the screen with the notch, or takes it away.
#[cfg(target_os = "macos")]
fn place_island(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let desk = handle.state::<Desk>();
        let screen = mac::screen().filter(|_| desk.mac.island.load(Ordering::Relaxed));
        let old = std::mem::replace(&mut *SCREEN.lock().unwrap(), screen);
        let window = handle.get_webview_window(ISLAND);
        let result = match (screen, window) {
            (None, Some(window)) => window.destroy().map_err(Into::into),
            (Some(screen), None) => make_island(&handle, &desk, screen),
            (Some(screen), Some(window)) if old != Some(screen) => window.set_position(island_place(screen)).map_err(Into::into),
            _ => Ok(()),
        };
        if let Err(error) = result {
            eprintln!("island: {error}");
        }
    });
}

#[cfg(target_os = "macos")]
fn island_place(screen: mac::Screen) -> tauri::LogicalPosition<f64> {
    tauri::LogicalPosition::new(screen.x + (screen.width - ISLAND_SIZE.0) / 2.0, screen.y)
}

#[cfg(target_os = "macos")]
fn make_island(app: &AppHandle, desk: &Desk, screen: mac::Screen) -> Result<()> {
    let place = island_place(screen);
    let notch = json!(Island { open: false, notch_width: screen.notch_width, notch_height: screen.notch_height });
    let window = WebviewWindowBuilder::new(app, ISLAND, WebviewUrl::App("island.html".into()))
        .title("Crewdy Island")
        .initialization_script(format!("{}\nwindow.__CREWDY_ISLAND__ = Object.freeze({notch});", desk.connect))
        .on_navigation(is_own_page)
        .inner_size(ISLAND_SIZE.0, ISLAND_SIZE.1)
        .position(place.x, place.y)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        // The app in front keeps the keys.
        .focused(false)
        .focusable(false)
        .accept_first_mouse(true)
        .skip_taskbar(true)
        .build()?;
    window.set_ignore_cursor_events(true)?;
    // SAFETY: the window is alive, and this runs on the main thread.
    unsafe { mac::float(window.ns_window()?) };
    // The level changes what macOS allows, so the place goes in again.
    Ok(window.set_position(place)?)
}

/// What the island knows about the mouse.
#[cfg(target_os = "macos")]
#[derive(Default)]
struct Watched {
    sent: Option<Island>,
}

#[cfg(target_os = "macos")]
impl Watched {
    fn follow(&mut self, app: &AppHandle, desk: &Desk) {
        let Some(screen) = *SCREEN.lock().unwrap() else {
            self.sent = None;
            return;
        };
        let open = self.sent.is_some_and(|sent| sent.open);
        let island = Island {
            open: mac::mouse().is_some_and(|mouse| is_on(screen, *desk.mac.shape.lock().unwrap(), mouse, open)),
            notch_width: screen.notch_width,
            notch_height: screen.notch_height,
        };
        if self.sent != Some(island) {
            self.sent = Some(island);
            desk.events.send(MOVED, json!(island));
            if let Some(window) = app.get_webview_window(ISLAND) {
                let _ = window.set_ignore_cursor_events(!island.open);
            }
        }
    }
}

/// Whether the mouse is on the part of the island that shows. An open island lets it go out a little.
#[cfg(target_os = "macos")]
fn is_on(screen: mac::Screen, (width, height): (f64, f64), (x, y): (f64, f64), open: bool) -> bool {
    let edge = if open { EDGE } else { 0.0 };
    let middle = screen.x + screen.width / 2.0;
    height > 0.0 && (x - middle).abs() <= width / 2.0 + edge && (screen.y..=screen.y + height + edge).contains(&y)
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg(target_os = "macos")]
enum Step {
    Start,
    End,
    Cancel,
}

/// Tells a held key from a short press and from a key of a shortcut, such as Fn with an arrow.
#[cfg(target_os = "macos")]
#[derive(Default)]
struct HoldKey {
    /// When the key went down, and how many keys were pressed then.
    down: Option<(Instant, u32)>,
    /// Another key or a mouse button went down with it, or the key hangs.
    broken: bool,
    speaks: bool,
}

#[cfg(target_os = "macos")]
impl HoldKey {
    const HOLD: Duration = Duration::from_millis(250);
    const LIMIT: Duration = Duration::from_secs(HOLD_SECONDS as u64);

    fn step(&mut self, is_down: bool, other: bool, presses: u32, now: Instant) -> Option<Step> {
        if !is_down {
            let ended = self.speaks.then_some(Step::End);
            *self = Self::default();
            return ended;
        }
        let (since, before) = *self.down.get_or_insert((now, presses));
        if self.broken {
            return None;
        }
        if other || presses != before || now - since >= Self::LIMIT {
            self.broken = true;
            return std::mem::take(&mut self.speaks).then_some(Step::Cancel);
        }
        if !self.speaks && now - since >= Self::HOLD {
            self.speaks = true;
            return Some(Step::Start);
        }
        None
    }

    /// The person turned the key off in the settings.
    fn stop(&mut self) -> Option<Step> {
        std::mem::take(self).speaks.then_some(Step::Cancel)
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn only_a_held_key_speaks() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut key = HoldKey::default();
        assert_eq!([key.step(true, false, 5, at(0)), key.step(true, false, 5, at(100)), key.step(false, false, 5, at(120))], [None; 3], "a short press");
        let held = [key.step(true, false, 5, at(200)), key.step(true, false, 5, at(460)), key.step(true, false, 5, at(900)), key.step(false, false, 5, at(950))];
        assert_eq!(held, [None, Some(Step::Start), None, Some(Step::End)]);
        let shortcut = [key.step(true, false, 5, at(1_000)), key.step(true, false, 6, at(1_050)), key.step(true, false, 6, at(1_900)), key.step(false, false, 6, at(2_000))];
        assert_eq!(shortcut, [None; 4], "another key first");
        let late = [key.step(true, false, 6, at(3_000)), key.step(true, false, 6, at(3_300)), key.step(true, false, 7, at(3_400)), key.step(true, false, 7, at(4_000)), key.step(false, false, 7, at(4_100))];
        assert_eq!(late, [None, Some(Step::Start), Some(Step::Cancel), None, None], "another key later");
        key.step(true, false, 7, at(5_000));
        key.step(true, false, 7, at(5_300));
        assert_eq!((key.stop(), key.stop()), (Some(Step::Cancel), None));
        key.step(true, false, 7, at(6_000));
        assert_eq!([key.step(true, false, 7, at(6_300)), key.step(true, false, 7, at(6_000 + 1_000 * HOLD_SECONDS as u64)), key.step(true, false, 7, at(200_000))], [Some(Step::Start), Some(Step::Cancel), None], "a key that hangs");
        let mut key = HoldKey::default();
        assert_eq!([key.step(true, true, 7, at(0)), key.step(true, false, 7, at(300))], [None; 2], "with Command or Shift");
    }

    #[test]
    fn the_mouse_counts_only_on_the_island() {
        let screen = mac::Screen { x: 100.0, y: -900.0, width: 1_000.0, notch_width: 180.0, notch_height: 32.0 };
        let shape = (240.0, 32.0);
        for (mouse, open, on) in [
            ((600.0, -900.0), false, true),
            ((720.0, -880.0), false, true),
            ((721.0, -880.0), false, false),
            ((725.0, -880.0), true, true),
            ((600.0, -860.0), true, true),
            ((600.0, -860.0), false, false),
            ((600.0, -901.0), true, false),
        ] {
            assert_eq!(is_on(screen, shape, mouse, open), on, "{mouse:?} {open}");
        }
        assert!(!is_on(screen, (0.0, 0.0), (600.0, -900.0), false), "nothing shows");
    }
}
