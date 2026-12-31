//! The browser of each bot. It is the Chrome, Chromium, Edge, or Brave of this computer with a profile of its own, never the
//! person's one. The bot opens a page, reads it as text, and acts on it with the tools of the gateway. Code decides from the
//! page itself, and never from the words of the bot, whether an action needs the person.

mod login;
mod pipe;
mod policy;
mod proxy;
mod teach;

pub use login::{Logins, forget_login, saved_logins};
pub use policy::{ACT, OPEN};
pub use teach::steps_prompt;

use crate::api::Crewdy;
use crate::approvals::{self, Ask};
use crate::fetch::Address;
use crate::harness::{find_program, testing};
use crate::history::cut;
use crate::sandbox::{self, Walls};
use crate::state::State;
use crate::turns::Job;
use crate::{Result, audit, bot_dir, only_mine, state_path};
use crewdy_protocol::Computer;
use login::Hidden;
use pipe::Pipe;
use policy::Element;
use proxy::Proxy;
use teach::Lesson;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

pub const READ: &str = "browser_read";
pub const LOGIN: &str = "request_login";

/// Claude Code gives up on a tool after 60 seconds.
const CALL_LIMIT: Duration = Duration::from_secs(48);
/// An answer of the person can come at the last moment, and the action still needs some seconds.
const ASK_LIMIT: Duration = Duration::from_secs(40);
/// One command of the browser itself.
const COMMAND: Duration = Duration::from_secs(15);
/// A browser has this long to start. The first start on a slow computer takes the most.
const START_LIMIT: Duration = Duration::from_secs(30);
/// A page has this long to load. The bot can go on with a page that still loads.
const LOAD: Duration = Duration::from_secs(20);
/// An action has this long to start a new page.
const REACT: Duration = Duration::from_millis(400);
const TICK: Duration = Duration::from_millis(50);
/// A browser that nobody used for this long closes.
const IDLE: Duration = Duration::from_secs(10 * 60);
/// A bot at work that did not use its browser for this long can lose it to another bot.
const REST: Duration = Duration::from_secs(60);
/// A control with no step of the person ends after this long.
const CONTROL_LIMIT: Duration = Duration::from_secs(30 * 60);
/// The most browsers that run at one time, because each one takes much memory.
const OPEN_LIMIT: usize = 3;
/// The words of a page in an error.
const QUOTE_LIMIT: usize = 1_000;
/// The part of a page that one read gives.
const TEXT_LIMIT: usize = 12_000;
const URL_LIMIT: usize = 2_000;
const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;
const PICTURE_QUALITY: u32 = 60;
const EMPTY: &str = "about:blank";
const WORLD: &str = "crewdy";
const SCRIPT: &str = include_str!("page.js");
const FOLDER: &str = "browser";
const CLOSED: &str = "Your browser has no open page. Call browser_open first.";
const MOVED: &str = "The page changed. Call browser_read again.";
/// What the person does when no browser is found.
pub const INSTALL: &str = "Install Google Chrome, Chromium, Microsoft Edge, or Brave.";

/// The browsers that Crewdy can drive: the name, the app on macOS, and the programs on Linux.
const BROWSERS: [(&str, &str, &[&str]); 4] = [
    ("Google Chrome", "Google Chrome.app/Contents/MacOS/Google Chrome", &["google-chrome-stable", "google-chrome"]),
    ("Chromium", "Chromium.app/Contents/MacOS/Chromium", &["chromium", "chromium-browser"]),
    ("Microsoft Edge", "Microsoft Edge.app/Contents/MacOS/Microsoft Edge", &["microsoft-edge-stable", "microsoft-edge"]),
    ("Brave", "Brave Browser.app/Contents/MacOS/Brave Browser", &["brave-browser", "brave"]),
];

/// The browser on this computer, or none.
pub fn installed() -> Option<(&'static str, PathBuf)> {
    if cfg!(target_os = "macos") {
        let folders: Vec<PathBuf> = std::iter::once("/Applications".into()).chain(std::env::home_dir().map(|home| home.join("Applications"))).collect();
        let place = |app: &str| folders.iter().map(|folder| folder.join(app)).find(|path| path.is_file());
        return BROWSERS.iter().find_map(|(name, app, _)| Some((*name, place(app)?)));
    }
    BROWSERS.iter().find_map(|(name, _, programs)| Some((*name, programs.iter().find_map(|program| find_program(program))?)))
}

fn options(profile: &std::path::Path, port: u16) -> Vec<String> {
    let mut options = vec![
        "--headless=new".into(),
        "--remote-debugging-pipe".into(),
        format!("--user-data-dir={}", profile.display()),
        format!("--proxy-server=http://127.0.0.1:{port}"),
        // Chrome skips a proxy for this computer. This rule takes that back, so each address goes through the check.
        "--proxy-bypass-list=<-loopback>".into(),
        "--webrtc-ip-handling-policy=disable_non_proxied_udp".into(),
    ];
    options.extend(["no-first-run", "no-default-browser-check", "disable-sync", "disable-extensions", "disable-background-networking", "disable-component-update", "mute-audio"].map(|name| format!("--{name}")));
    if testing() {
        // A test must not open the Keychain of the person.
        options.push(if cfg!(target_os = "macos") { "--use-mock-keychain" } else { "--password-store=basic" }.into());
    }
    options.push(EMPTY.into());
    options
}

/// How far a key moves the choice of a list. A space opens a list, and the person could not see it.
fn list_step(key: &str) -> Option<i32> {
    match key {
        "ArrowDown" => Some(1),
        "ArrowUp" => Some(-1),
        " " => Some(0),
        _ => None,
    }
}

/// What Crewdy knows about the page of a browser.
struct Seen {
    /// The debugging session of the one tab. Empty before it is there.
    session: String,
    /// The frame of the page itself, and the frames in it.
    frame: String,
    inner: HashSet<String>,
    loading: bool,
    /// Sites that the person opened for this bot, until the browser closes.
    sites: HashSet<String>,
    /// The person has the control, so the bot waits.
    control: bool,
    /// The steps of the person, while they teach a task.
    lesson: Option<Lesson>,
    /// An address that the page wanted and that this bot may not open.
    blocked: Option<String>,
    /// What a page said in a window of the browser.
    said: Vec<String>,
    /// A new tab that a page wants. It opens in the one tab.
    popup: Option<String>,
    /// What the person typed to sign in. No result has it.
    hidden: Vec<Hidden>,
    used: Instant,
    /// When the work of this thread must be over. The window has its own calls at the same time.
    until: Option<(ThreadId, Instant)>,
}

impl Seen {
    fn new() -> Self {
        Self {
            session: String::new(),
            frame: String::new(),
            inner: HashSet::new(),
            loading: false,
            sites: HashSet::new(),
            control: false,
            lesson: None,
            blocked: None,
            said: Vec::new(),
            popup: None,
            hidden: Vec::new(),
            used: Instant::now(),
            until: None,
        }
    }
}

/// Holds the time limit of a call, and takes it away at each way out of the call.
struct Limit<'a>(&'a Browser);

impl Drop for Limit<'_> {
    fn drop(&mut self) {
        self.0.seen().until = None;
    }
}

pub struct Browser {
    pipe: Arc<Pipe>,
    seen: Arc<Mutex<Seen>>,
    /// One tool of the bot runs at a time.
    busy: Mutex<()>,
}

/// What the thread that reads the events of a browser needs.
struct Ears {
    bot: String,
    seen: Arc<Mutex<Seen>>,
    proxy: Arc<Proxy>,
}

/// The open browsers by bot, and their one way to the web.
#[derive(Default)]
pub struct Browsers {
    open: Mutex<HashMap<String, Arc<Browser>>>,
    /// Held while a browser starts, so two calls at once start one browser each and stay under the limit.
    starting: Mutex<()>,
    proxy: Mutex<Option<Arc<Proxy>>>,
}

impl Browsers {
    fn get(&self, bot: &str) -> Option<Arc<Browser>> {
        self.open.lock().unwrap().get(bot).filter(|browser| browser.pipe.is_open()).cloned()
    }

    fn proxy(&self, local: bool) -> Result<Arc<Proxy>> {
        let mut proxy = self.proxy.lock().unwrap();
        if let Some(proxy) = &*proxy {
            return Ok(proxy.clone());
        }
        Ok(proxy.insert(Arc::new(proxy::start(local)?)).clone())
    }

    pub fn close(&self, bot: &str) {
        let browser = self.open.lock().unwrap().remove(bot);
        if let Some(browser) = browser {
            browser.pipe.close();
        }
    }

    /// Closes the browser that nobody used for the longest time when no more can open. One that the person controls, that
    /// works in a call, or that waits for a sign-in stays. `works` says whether a bot is in a turn, because a bot also thinks
    /// between two calls.
    fn make_room(&self, signs_in: &[String], works: impl Fn(&str) -> bool) -> Result<()> {
        let mut open = self.open.lock().unwrap();
        open.retain(|_, browser| browser.pipe.is_open());
        if open.len() < OPEN_LIMIT {
            return Ok(());
        }
        let rests = |bot: &str, browser: &Browser| !works(bot) || browser.seen().used.elapsed() > REST;
        let free = |(bot, browser): &(&String, &Arc<Browser>)| !signs_in.contains(bot) && !browser.seen().control && browser.busy.try_lock().is_ok() && rests(bot, browser);
        let oldest = open.iter().filter(free).min_by_key(|(_, browser)| browser.seen().used).map(|(bot, _)| bot.clone());
        let bot = oldest.ok_or_else(|| format!("The browsers of {OPEN_LIMIT} other bots work now, and no more can open. Try again in a minute."))?;
        let browser = open.remove(&bot);
        drop(open);
        if let Some(browser) = browser {
            browser.pipe.close();
        }
        Ok(())
    }

    /// The bots whose browser the person took and then left alone.
    fn left_alone(&self) -> Vec<String> {
        let open = self.open.lock().unwrap();
        let alone = |browser: &Browser| { let seen = browser.seen(); seen.control && seen.used.elapsed() > CONTROL_LIMIT };
        open.iter().filter(|(_, browser)| alone(browser)).map(|(bot, _)| bot.clone()).collect()
    }

    fn close_idle(&self) {
        let idle: Vec<String> = self.open.lock().unwrap().iter().filter(|(_, browser)| browser.is_idle()).map(|(bot, _)| bot.clone()).collect();
        idle.iter().for_each(|bot| self.close(bot));
    }

    pub fn close_all(&self) {
        let all: Vec<Arc<Browser>> = self.open.lock().unwrap().drain().map(|(_, browser)| browser).collect();
        thread::scope(|scope| all.iter().for_each(|browser| drop(scope.spawn(|| browser.pipe.close()))));
    }
}

impl Browser {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap()
    }

    fn is_idle(&self) -> bool {
        // A tool that waits for the person holds `busy`.
        !self.pipe.is_open() || (!self.seen().control && self.seen().used.elapsed() > IDLE && self.busy.try_lock().is_ok())
    }

    fn limit(&self, until: Instant) -> Limit<'_> {
        self.seen().until = Some((thread::current().id(), until));
        Limit(self)
    }

    fn call(&self, method: &str, params: &Value) -> Result<Value> {
        let (session, until) = { let seen = self.seen(); (seen.session.clone(), seen.until) };
        let left = until.filter(|(thread, _)| *thread == thread::current().id()).map(|(_, until)| until.saturating_duration_since(Instant::now()));
        if left == Some(Duration::ZERO) {
            return Err("The browser took too long. Read the page before you try again.".into());
        }
        self.pipe.call(&session, method, params, left.unwrap_or(COMMAND).min(COMMAND))
    }

    /// Runs a command of `page.js` in the document that shows now.
    fn ask_page(&self, command: &str, input: &Value) -> Result<Value> {
        let frame = self.seen().frame.clone();
        let world = self.call("Page.createIsolatedWorld", &json!({"frameId": frame, "worldName": WORLD}))?;
        let params = json!({
            "functionDeclaration": SCRIPT, "executionContextId": world["executionContextId"], "returnByValue": true,
            "arguments": [{"value": command}, {"value": input}]
        });
        // An error of the browser can quote its input, and a sign-in goes through here.
        let mut answer = self.call("Runtime.callFunctionOn", &params).map_err(|_| MOVED)?;
        if !answer["exceptionDetails"].is_null() {
            return Err("Crewdy could not read this page".into());
        }
        Ok(answer["result"]["value"].take())
    }

    /// The address of the page, or none for the empty page.
    fn place(&self) -> Result<Option<(Address, String, String)>> {
        let place = self.ask_page("place", &Value::Null)?;
        let text = |name: &str| place[name].as_str().unwrap_or_default().to_string();
        match Address::parse(&text("url")) {
            Ok(address) => Ok(Some((address, text("url"), text("title")))),
            Err(_) => Ok(None),
        }
    }

    /// Opens an address and waits for the page. The proxy and `listen` check it again.
    fn go(&self, address: &Address, limit: Duration) -> Result<()> {
        self.start_step();
        let answer = self.call("Page.navigate", &json!({"url": policy::full(address)}))?;
        self.settle(limit);
        let error = answer["errorText"].as_str().unwrap_or_default();
        if error.is_empty() || error == "net::ERR_ABORTED" || self.seen().blocked.is_some() {
            return Ok(());
        }
        Err(format!("{} did not open: {}", address.origin(), error.trim_start_matches("net::")).into())
    }

    /// An error when the person took the control while the bot waited for an answer.
    fn free(&self) -> Result<()> {
        if self.seen().control { Err("The person took the control of your browser, so nothing happened. Call browser_read to go on after them.".into()) } else { Ok(()) }
    }

    fn start_step(&self) {
        let mut seen = self.seen();
        (seen.blocked, seen.popup) = (None, None);
        seen.said.clear();
        seen.used = Instant::now();
    }

    /// Waits until the page has loaded, or for as long as the limit.
    fn settle(&self, limit: Duration) {
        let start = Instant::now();
        let limit = limit.min(LOAD);
        thread::sleep(REACT);
        let popup = self.seen().popup.take();
        if let Some(address) = popup.and_then(|url| Address::parse(&url).ok()) {
            let _ = self.call("Page.navigate", &json!({"url": policy::full(&address)}));
            thread::sleep(REACT);
        }
        while self.seen().loading && self.pipe.is_open() && start.elapsed() < limit {
            thread::sleep(TICK);
        }
        self.seen().used = Instant::now();
    }

    fn mouse(&self, kind: &str, x: f64, y: f64, more: &Value) -> Result<()> {
        let mut params = json!({"type": kind, "x": x, "y": y});
        if let (Some(params), Some(more)) = (params.as_object_mut(), more.as_object()) {
            params.extend(more.clone());
        }
        self.call("Input.dispatchMouseEvent", &params).map(drop)
    }

    fn click(&self, x: f64, y: f64, count: u32) -> Result<()> {
        self.mouse("mouseMoved", x, y, &json!({}))?;
        for kind in ["mousePressed", "mouseReleased"] {
            self.mouse(kind, x, y, &json!({"button": "left", "clickCount": count}))?;
        }
        Ok(())
    }

    fn key(&self, key: &Key) -> Result<()> {
        let mut params = json!({"key": key.key, "code": key.code, "windowsVirtualKeyCode": key.number, "modifiers": key.held});
        params["type"] = json!(if key.text.is_empty() { "rawKeyDown" } else { "keyDown" });
        if !key.text.is_empty() {
            params["text"] = json!(key.text);
        }
        self.call("Input.dispatchKeyEvent", &params)?;
        params["type"] = json!("keyUp");
        self.call("Input.dispatchKeyEvent", &params).map(drop)
    }

    /// Hides what the person typed to sign in, also as a page address writes it.
    fn hide(&self, text: &str) -> String {
        let hidden = self.seen().hidden.clone();
        hidden.iter().fold(text.to_string(), |text, hidden| hidden.mask(&text))
    }
}

/// One key, with the names of the browser's own key events.
#[derive(Default)]
struct Key {
    key: String,
    code: String,
    number: u64,
    text: String,
    /// Alt is 1, Control is 2, Command is 4, and Shift is 8.
    held: u64,
}

/// The keys that a bot can press.
fn key_named(name: &str) -> Option<Key> {
    let (number, text) = match name {
        "Enter" => (13, "\r"),
        "Tab" => (9, ""),
        "Escape" => (27, ""),
        "Space" => (32, " "),
        "ArrowLeft" => (37, ""),
        "ArrowUp" => (38, ""),
        "ArrowRight" => (39, ""),
        "ArrowDown" => (40, ""),
        _ => return None,
    };
    Some(Key { key: if name == "Space" { " " } else { name }.into(), code: name.into(), number, text: text.into(), held: 0 })
}

impl Crewdy {
    fn walls_of(&self, bot: &str) -> Result<Walls> {
        Ok(Walls::new(&sandbox::of(State::load(&state_path())?.bot(bot).ok_or("This bot is not in your crew")?)))
    }

    /// The browser of a bot. It starts when none runs.
    fn browser(&'static self, bot: &str) -> Result<Arc<Browser>> {
        if let Some(browser) = self.browsers.get(bot) {
            return Ok(browser);
        }
        let _starting = self.browsers.starting.lock().unwrap();
        if let Some(browser) = self.browsers.get(bot) {
            return Ok(browser);
        }
        self.browsers.close(bot);
        State::load(&state_path())?.bot(bot).ok_or("This bot is not in your crew")?;
        let (_, program) = installed().ok_or_else(|| format!("No browser is on this computer that bots can use. {INSTALL}"))?;
        self.browsers.make_room(&self.logins.list().into_iter().map(|login| login.bot).collect::<Vec<_>>(), |bot| self.queue.is_working(bot))?;
        let proxy = self.browsers.proxy(self.host.opens_local_pages())?;
        let profile = bot_dir(bot).join(FOLDER);
        std::fs::create_dir_all(&profile)?;
        only_mine(&bot_dir(bot))?;
        only_mine(&profile)?;
        let seen = Arc::new(Mutex::new(Seen::new()));
        let options = options(&profile, proxy.port);
        let ears = Ears { bot: bot.into(), seen: seen.clone(), proxy };
        let pipe = Pipe::start(&program, &options, move |pipe, session, event, params| self.hear(&ears, pipe, session, event, params))?;
        let browser = Arc::new(Browser { pipe, seen, busy: Mutex::default() });
        prepare(&browser).map_err(|error| format!("The browser did not start: {error}"))?;
        self.browsers.open.lock().unwrap().insert(bot.into(), browser.clone());
        Ok(browser)
    }

    /// Takes the events of a browser, on the thread that reads its pipe.
    fn hear(&self, ears: &Ears, pipe: &Pipe, session: &str, event: &str, params: &Value) {
        let Ears { bot, seen, proxy } = ears;
        let of_page = |seen: &Seen| params["frameId"] == json!(seen.frame);
        match event {
            "Target.attachedToTarget" => {
                let mut seen = seen.lock().unwrap();
                if seen.session.is_empty() {
                    seen.session = params["sessionId"].as_str().unwrap_or_default().into();
                    seen.frame = params["targetInfo"]["targetId"].as_str().unwrap_or_default().into();
                } else {
                    // The new tab never ran. Its page opens in the one tab, where each address is checked.
                    pipe.post("", "Target.closeTarget", &json!({"targetId": params["targetInfo"]["targetId"]}));
                }
            }
            "Page.frameAttached" => drop(seen.lock().unwrap().inner.insert(params["frameId"].as_str().unwrap_or_default().into())),
            "Page.frameDetached" if params["reason"] == "remove" => drop(seen.lock().unwrap().inner.remove(params["frameId"].as_str().unwrap_or_default())),
            "Page.frameNavigated" if params["frame"]["parentId"].is_null() => {
                let mut seen = seen.lock().unwrap();
                seen.frame = params["frame"]["id"].as_str().unwrap_or_default().into();
                seen.inner.clear();
            }
            "Page.windowOpen" => seen.lock().unwrap().popup = params["url"].as_str().map(Into::into),
            "Page.frameStartedLoading" | "Page.frameStoppedLoading" => {
                let mut seen = seen.lock().unwrap();
                if of_page(&seen) {
                    seen.loading = event == "Page.frameStartedLoading";
                }
            }
            "Fetch.authRequired" => {
                let ours = params["authChallenge"]["source"] == "Proxy";
                let answer = if ours {
                    json!({"response": "ProvideCredentials", "username": proxy::USER, "password": proxy.password})
                } else {
                    json!({"response": "CancelAuth"})
                };
                pipe.post(session, "Fetch.continueWithAuth", &json!({"requestId": params["requestId"], "authChallengeResponse": answer}));
            }
            "Fetch.requestPaused" => {
                let url = params["request"]["url"].as_str().unwrap_or_default();
                // Any frame that is not known as a part of the page counts as the page.
                let inner = params["frameId"].as_str().is_some_and(|frame| seen.lock().unwrap().inner.contains(frame));
                if inner || self.may_go(bot, seen, url) {
                    return pipe.post(session, "Fetch.continueRequest", &json!({"requestId": params["requestId"]}));
                }
                seen.lock().unwrap().blocked = Some(url.into());
                pipe.post(session, "Fetch.failRequest", &json!({"requestId": params["requestId"], "errorReason": "Aborted"}));
                let site = Address::parse(url).map_or_else(|_| cut(url, 100), |address| address.origin());
                let event = audit::Event { bot, tool: OPEN, kind: "result", input: &site, result: "blocked: this site is not on the list of the bot", who: "Crewdy" };
                if let Err(error) = audit::write(&self.db, &event) {
                    eprintln!("audit: {error}");
                }
            }
            "Page.javascriptDialogOpening" => {
                let kind = params["type"].as_str().unwrap_or_default();
                let yes = ["alert", "beforeunload"].contains(&kind);
                pipe.post(session, "Page.handleJavaScriptDialog", &json!({"accept": yes}));
                if kind != "beforeunload" {
                    let said = format!("{} ({})", cut(params["message"].as_str().unwrap_or_default(), 300), if yes { "closed" } else { "Crewdy answered no" });
                    seen.lock().unwrap().said.push(said);
                }
            }
            // The next call starts a new browser.
            "Inspector.targetCrashed" => pipe.post("", "Browser.close", &json!({})),
            _ => {}
        }
    }

    /// Whether the tab of a bot can go to an address with no question.
    fn may_go(&self, bot: &str, seen: &Mutex<Seen>, url: &str) -> bool {
        let Ok(address) = Address::parse(url) else { return false };
        // The person who has the control decides with each click.
        seen.lock().unwrap().control || self.is_open_site(bot, seen, &address)
    }

    fn is_open_site(&self, bot: &str, seen: &Mutex<Seen>, address: &Address) -> bool {
        let site = policy::site(&address.host);
        let ask = Ask { tool: OPEN.into(), input: address.origin(), reviewed: true, ..Ask::default() };
        let level = approvals::level(&self.db, bot, &ask).unwrap_or(Some("never"));
        let on_list = || self.walls_of(bot).is_ok_and(|walls| walls.reaches(&address.host) || walls.reaches(site));
        match level {
            Some("never") => false,
            Some("allow") if !self.is_strict() => true,
            // A question at each visit still ends with the page open.
            Some(_) => seen.lock().unwrap().sites.contains(site),
            None => seen.lock().unwrap().sites.contains(site) || on_list(),
        }
    }

    /// Runs one browser tool of a bot.
    pub(crate) fn use_browser(&'static self, job: &Job, tool: &str, input: &Value) -> Result<String> {
        let start = Instant::now();
        let browser = self.browser(&job.bot)?;
        let _busy = browser.busy.try_lock().map_err(|_| "Your browser still works on another call. Use one browser tool at a time.")?;
        while browser.seen().control {
            self.still_runs(job)?;
            if start.elapsed() > ASK_LIMIT {
                return Err(format!("The person has the control of your browser now. Call {tool} again with the same input to wait longer.").into());
            }
            thread::sleep(TICK);
        }
        self.still_runs(job)?;
        browser.seen().used = Instant::now();
        let _limit = browser.limit(start + CALL_LIMIT);
        let ask_left = || ASK_LIMIT.saturating_sub(start.elapsed());
        let left = |browser: &Browser| {
            browser.seen().used = Instant::now();
            CALL_LIMIT.saturating_sub(start.elapsed())
        };
        match tool {
            OPEN => {
                let address = Address::parse(input["url"].as_str().unwrap_or_default().trim())?;
                self.enter(job, &browser, &address, ask_left())?;
                browser.go(&address, left(&browser))?;
                if browser.seen().blocked.is_some() {
                    return self.after(job, &browser, "The page did not open.");
                }
                self.page_text(job, &browser, 0)
            }
            READ => {
                self.open_page_of(job, &browser, ask_left())?;
                browser.start_step();
                self.page_text(job, &browser, usize::try_from(input["from"].as_u64().unwrap_or(0)).unwrap_or(0))
            }
            ACT => {
                let page = self.open_page_of(job, &browser, ask_left())?;
                let done = self.act(job, &browser, &page, input, &ask_left, &left)?;
                self.after(job, &browser, &done)
            }
            _ => {
                self.open_page_of(job, &browser, ask_left())?;
                self.request_login(job, &browser, input["reason"].as_str().unwrap_or_default().trim(), start)
            }
        }
    }

    /// An error when the turn ended while its call waited for the person, so nothing happens after a Stop.
    fn still_runs(&self, job: &Job) -> Result<()> {
        if self.queue.stop_of(job).is_some_and(|stop| !stop.is_stopped()) { Ok(()) } else { Err("This turn ended".into()) }
    }

    /// Asks the person before the bot opens a site that is not on its list, or an address that does something.
    fn enter(&'static self, job: &Job, browser: &Browser, address: &Address, wait: Duration) -> Result<()> {
        let kind = policy::link_kind("", &address.path);
        let open = self.is_open_site(&job.bot, &browser.seen, address);
        let ask = Ask {
            tool: OPEN.into(),
            title: format!("Open {} in its browser", address.host),
            input: policy::full(address),
            kind,
            flagged: !open,
            reviewed: true,
            ..Ask::default()
        };
        self.permit(job, &ask, wait)?;
        browser.free()?;
        self.still_runs(job)?;
        browser.seen().sites.insert(policy::site(&address.host).into());
        Ok(())
    }

    /// The page that is open, when this bot may see it. A redirect or the person can have left another site there.
    fn open_page_of(&'static self, job: &Job, browser: &Browser, wait: Duration) -> Result<Address> {
        let (address, ..) = browser.place()?.ok_or(CLOSED)?;
        if !self.is_open_site(&job.bot, &browser.seen, &address) {
            self.enter(job, browser, &Address { path: "/".into(), ..address.clone() }, wait)?;
        }
        Ok(address)
    }

    /// The page as text, from a place in it.
    fn page_text(&'static self, job: &Job, browser: &Browser, from: usize) -> Result<String> {
        let Some((address, url, title)) = browser.place()? else {
            return self.after(job, browser, "No page is open.");
        };
        if !self.is_open_site(&job.bot, &browser.seen, &address) {
            return self.after(job, browser, "The browser is on another site now.");
        }
        let page = browser.ask_page("read", &Value::Null)?;
        // Before the cut, so no part of a hidden value stays at the end of a part.
        let all = browser.hide(page["text"].as_str().unwrap_or_default());
        let part: String = all.chars().skip(from).take(TEXT_LIMIT).collect();
        let end = from + part.chars().count();
        let more = if all.chars().count() > end { format!("\n\n(The page goes on. Call {READ} with from = {end} for the next part.)") } else { String::new() };
        let text = format!("Address: {}\nTitle: {title}\n{}\n{part}{more}", cut(&browser.hide(&url), URL_LIMIT), notes(browser));
        Ok(self.page_data(job, browser, &the_page(&address), &text))
    }

    /// What the browser shows after an action, in a few lines.
    fn after(&'static self, job: &Job, browser: &Browser, done: &str) -> Result<String> {
        let place = browser.place()?;
        let Some((address, url, title)) = place else {
            return Ok(format!("{done}\n\n{}", self.page_data(job, browser, "a page with no address", &notes(browser))));
        };
        let known = self.is_open_site(&job.bot, &browser.seen, &address);
        let (url, title) = if known { (cut(&browser.hide(&url), URL_LIMIT), title) } else { (address.origin(), String::new()) };
        let text = format!("Address: {url}\nTitle: {title}\n{}", notes(browser));
        Ok(format!("{done} Call {READ} to see the page.\n\n{}", self.page_data(job, browser, &the_page(&address), &text)))
    }

    fn page_data(&self, job: &Job, browser: &Browser, source: &str, text: &str) -> String {
        self.as_data(&job.bot, READ, source, "data_from_page", &browser.hide(text))
    }

    /// Does one action on the page. Returns what it did.
    fn act(&'static self, job: &Job, browser: &Browser, page: &Address, input: &Value, ask_left: &dyn Fn() -> Duration, left: &dyn Fn(&Browser) -> Duration) -> Result<String> {
        let (action, text) = (input["action"].as_str().unwrap_or_default(), input["text"].as_str().unwrap_or_default());
        match action {
            "scroll" => {
                let step = match text {
                    "up" => -1,
                    "" | "down" => 1,
                    _ => return Err("Scroll up or down".into()),
                };
                browser.start_step();
                browser.mouse("mouseWheel", f64::from(WIDTH / 2), f64::from(HEIGHT / 2), &json!({"deltaX": 0, "deltaY": step * 700}))?;
                browser.settle(left(browser));
                return Ok(format!("Scrolled {}.", if step > 0 { "down" } else { "up" }));
            }
            "back" => {
                browser.start_step();
                return Ok(if browser.back(left(browser))? { "Went back." } else { "This is the first page." }.into());
            }
            "click" | "type" | "select" | "press" => {}
            _ => return Err("Use click, type, select, press, scroll, or back".into()),
        }
        let number = &input["element"];
        let find = || -> Result<Element> {
            let found = browser.ask_page("describe", &json!({"element": number}))?;
            serde_json::from_value(found).map_err(|_| "This element is not on the page any more. Call browser_read again.".into())
        };
        let element = find()?;
        let quoted = |words: &str| self.page_data(job, browser, &the_page(page), &cut(&browser.hide(words), QUOTE_LIMIT));
        if action == "select" && !element.options.is_empty() && !element.options.iter().any(|option| option == text) {
            return Err(format!("The list has no such choice. The choices are in the data.\n\n{}", quoted(&element.options.join(", "))).into());
        }
        element.check(action, text)?;
        let open = |address: &Address| self.is_open_site(&job.bot, &browser.seen, address);
        if let Some(link) = element.plain_link(action, open) {
            browser.go(&link, left(browser))?;
            return Ok("Opened the link.".into());
        }
        if !element.only_moves(action, text, open) {
            let (kind, mut detail) = (element.kind(action, text), browser.hide(&element.card(page, action, text)));
            if let Some(link) = Address::parse(&element.link).ok().filter(|link| !open(link)) {
                detail += &format!("\nA yes also lets this bot use all of {} until its browser closes.", policy::site(&link.host));
            }
            let title = format!("{} on {}", element.verb(action), page.host);
            self.permit(job, &Ask { tool: ACT.into(), title, input: detail, kind, flagged: true, ..Ask::default() }, ask_left())?;
            browser.free()?;
            self.still_runs(job)?;
            // The person said yes to what they saw, and the page can change while they think.
            if browser.place()?.is_none_or(|(now, ..)| now != *page) || find()? != element {
                return Err("The page changed while the person decided, so nothing happened. Call browser_read again.".into());
            }
            // A yes to a link is a yes to the site that it names.
            if let Ok(link) = Address::parse(&element.link) {
                browser.seen().sites.insert(policy::site(&link.host).into());
            }
        }
        browser.start_step();
        let focus = |select: bool| -> Result<()> {
            let took = browser.ask_page("focus", &json!({"element": number, "select": select}))? == true;
            if took { Ok(()) } else { Err("This element does not take text".into()) }
        };
        let done = match action {
            "click" => {
                let point = browser.ask_page("point", &json!({"element": number}))?;
                let (Some(x), Some(y)) = (point["x"].as_f64(), point["y"].as_f64()) else {
                    return Err(match point["covered"].as_str() {
                        Some(covered) => format!("Something covers this element. Close it first, or read the page again. Its words are in the data.\n\n{}", quoted(covered)).into(),
                        None => "This element is gone. Call browser_read again.".into(),
                    });
                };
                browser.click(x, y, 1)?;
                "Clicked."
            }
            "type" => {
                focus(true)?;
                if text.is_empty() {
                    browser.key(&Key { key: "Backspace".into(), code: "Backspace".into(), number: 8, ..Key::default() })?;
                } else {
                    browser.call("Input.insertText", &json!({"text": text}))?;
                }
                "Typed the text."
            }
            "select" => {
                if browser.ask_page("choose", &json!({"element": number, "text": text}))? != true {
                    return Err("The list has no such choice".into());
                }
                "Picked it."
            }
            _ => {
                focus(false)?;
                browser.key(&key_named(text).ok_or("Crewdy has no such key")?)?;
                "Pressed the key."
            }
        };
        browser.settle(left(browser));
        Ok(done.into())
    }

    /// What the window shows of the browser of a bot.
    pub(crate) fn computer(&self, bot: &str, picture: bool) -> Result<Computer> {
        let mut computer = Computer { browser: installed().map(|(name, _)| name.into()).unwrap_or_default(), width: WIDTH, height: HEIGHT, ..Computer::default() };
        let Some(browser) = self.browsers.get(bot) else {
            return Ok(computer);
        };
        {
            let seen = browser.seen();
            (computer.open, computer.control, computer.steps) = (true, seen.control, seen.lesson.as_ref().map(Lesson::lines));
            computer.steps_full = seen.lesson.as_ref().is_some_and(|lesson| lesson.full);
        }
        // A page that loads has no place for a moment.
        if let Ok(Some((_, url, title))) = browser.place() {
            (computer.url, computer.title) = (cut(&browser.hide(&url), URL_LIMIT), browser.hide(&title));
        }
        if picture {
            let shot = browser.call("Page.captureScreenshot", &json!({"format": "jpeg", "quality": PICTURE_QUALITY}))?;
            computer.picture = shot["data"].as_str().unwrap_or_default().into();
        }
        Ok(computer)
    }

    /// The person takes the control of a browser, or gives it back. The bot can go on with the page that the person left.
    pub(crate) fn control_computer(&'static self, bot: &str, on: bool, who: &str) -> Result<()> {
        let browser = if on { Some(self.browser(bot)?) } else { self.browsers.get(bot) };
        let Some(browser) = browser else { return Ok(()) };
        let place = if on { None } else { browser.place().ok().flatten() };
        if !on {
            browser.note_typed();
        }
        // What the person typed must be out of reach before the bot goes on, also on the pages before this one.
        let hidden = || browser.ask_page("guard", &Value::Null).and_then(|_| browser.call("Page.resetNavigationHistory", &json!({})));
        if !on && browser.pipe.is_open() && hidden().is_err() {
            return Err("The page still loads, so the bot does not get it yet. Give it back again in a moment.".into());
        }
        {
            let mut seen = browser.seen();
            (seen.control, seen.used) = (on, Instant::now());
            // The steps of a lesson stay until the window has them, also when Crewdy ends a control that the person forgot.
            if on {
                seen.lesson = None;
            }
            if let Some((address, ..)) = place {
                seen.sites.insert(policy::site(&address.host).into());
            }
        }
        let result = if on { "taken" } else { "given back" };
        audit::write(&self.db, &audit::Event { bot, tool: "browser_control", kind: "decision", input: "", result, who })?;
        self.changed();
        Ok(())
    }

    /// Ends each control that the person forgot, then closes the browsers that nobody uses. A page that hangs cannot hide
    /// what the person typed, so its browser closes, and the next round does not wait for it again.
    pub(crate) fn rest_browsers(&'static self) {
        for bot in self.browsers.left_alone() {
            if let Err(error) = self.control_computer(&bot, false, "Crewdy") {
                eprintln!("browser: {error}");
                self.browsers.close(&bot);
                self.changed();
            }
        }
        self.browsers.close_idle();
    }

    /// One click, key, or move of the person. Crewdy keeps nothing of it, but for the steps of a task that they teach.
    pub(crate) fn steer_computer(&self, bot: &str, step: &Value) -> Result<()> {
        let browser = self.browsers.get(bot).ok_or("This browser is closed")?;
        if !browser.seen().control {
            return Err("Take the control first".into());
        }
        browser.seen().used = Instant::now();
        let number = |name: &str| step[name].as_f64().unwrap_or(0.0);
        let text = |name: &str| step[name].as_str().unwrap_or_default().to_string();
        let whole = |name: &str| step[name].as_u64().unwrap_or(0);
        let (x, y) = (number("x").clamp(0.0, WIDTH.into()), number("y").clamp(0.0, HEIGHT.into()));
        // A page that cannot be read gets the plain click or key.
        let on_list = |input: &Value| browser.ask_page("list", input).is_ok_and(|done| done == true);
        browser.watch(step);
        browser.start_step();
        match step["kind"].as_str().unwrap_or_default() {
            "go" => return browser.go(&Address::parse(text("url").trim())?, LOAD),
            "back" => return browser.back(LOAD).map(drop),
            "click" if on_list(&json!({"x": x, "y": y})) => {}
            "key" if list_step(&text("key")).is_some_and(|by| on_list(&json!({"by": by}))) => {}
            "click" => browser.click(x, y, u32::try_from(whole("count")).unwrap_or(1).clamp(1, 3))?,
            "scroll" => browser.mouse("mouseWheel", x, y, &json!({"deltaX": number("dx"), "deltaY": number("dy")}))?,
            "text" => browser.call("Input.insertText", &json!({"text": text("text")})).map(drop)?,
            "key" => browser.key(&Key { key: text("key"), code: text("code"), number: whole("number"), text: text("text"), held: whole("held") })?,
            _ => return Err("Crewdy has no such step".into()),
        }
        // A link can want a new tab.
        thread::sleep(TICK);
        let popup = browser.seen().popup.take();
        popup.and_then(|url| Address::parse(&url).ok()).map_or(Ok(()), |address| browser.go(&address, LOAD))
    }

    /// Closes the browser of a bot, and deletes its profile with its cookies and sign-ins.
    pub(crate) fn reset_browser(&self, bot: &str) -> Result<()> {
        State::load(&state_path())?.bot(bot).ok_or("This bot is not in your crew")?;
        self.end_work(bot, "You reset the browser of this bot");
        self.browsers.close(bot);
        let profile = bot_dir(bot).join(FOLDER);
        // The last parts of the browser can still write for a moment, and then the folder is not empty.
        let mut left = 20;
        while profile.exists() {
            match std::fs::remove_dir_all(&profile) {
                Err(error) if left == 0 => return Err(error.into()),
                Err(_) => thread::sleep(Duration::from_millis(100)),
                Ok(()) => {}
            }
            left -= 1;
        }
        self.changed();
        Ok(())
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.pipe.close();
    }
}

fn the_page(address: &Address) -> String {
    format!("the page {}", address.origin())
}

/// What happened that the bot did not ask for.
fn notes(browser: &Browser) -> String {
    let seen = browser.seen();
    let mut notes: Vec<String> = seen.said.iter().map(|said| format!("The page showed a message: {said}")).collect();
    if let Some(url) = &seen.blocked {
        notes.push(format!("The page wanted to go to {}, which is not on your list, so Crewdy stopped it. When you need it, call {OPEN} with that address, and the person decides.", cut(url, URL_LIMIT)));
    }
    if seen.loading {
        notes.push("The page still loads.".into());
    }
    notes.join("\n")
}

impl Browser {
    /// Goes back one page. False when there is none.
    fn back(&self, limit: Duration) -> Result<bool> {
        let history = self.call("Page.getNavigationHistory", &json!({}))?;
        let now = usize::try_from(history["currentIndex"].as_u64().unwrap_or(0))?;
        let Some(entry) = now.checked_sub(1).and_then(|before| history["entries"].get(before)).filter(|entry| entry["url"] != EMPTY) else {
            return Ok(false);
        };
        self.call("Page.navigateToHistoryEntry", &json!({"entryId": entry["id"]}))?;
        self.settle(limit);
        Ok(true)
    }
}

/// Sets up the one tab before it opens a page.
fn prepare(browser: &Browser) -> Result<()> {
    let start = Instant::now();
    let _limit = browser.limit(start + START_LIMIT);
    // A new tab waits until Crewdy closes it, so it loads nothing.
    let attach = json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true, "filter": [{"type": "page"}]});
    browser.pipe.call("", "Target.setAutoAttach", &attach, START_LIMIT)?;
    while browser.seen().session.is_empty() {
        if start.elapsed() > START_LIMIT {
            return Err("it has no tab".into());
        }
        thread::sleep(TICK);
    }
    browser.pipe.call("", "Browser.setDownloadBehavior", &json!({"behavior": "deny"}), COMMAND)?;
    for (method, params) in [
        ("Page.enable", json!({})),
        ("Inspector.enable", json!({})),
        // A page that the browser loads ahead of a click has a frame of its own.
        ("Page.setPrerenderingAllowed", json!({"isAllowed": false})),
        // A page that asks for a file gets none.
        ("Page.setInterceptFileChooserDialog", json!({"enabled": true})),
        ("Fetch.enable", json!({"patterns": [{"resourceType": "Document"}], "handleAuthRequests": true})),
        ("Emulation.setDeviceMetricsOverride", json!({"width": WIDTH, "height": HEIGHT, "deviceScaleFactor": 1, "mobile": false})),
        ("Runtime.runIfWaitingForDebugger", json!({})),
    ] {
        browser.call(method, &params)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A browser that gives each command an empty answer.
    fn browser(used: Duration) -> Arc<Browser> {
        let pipe = Pipe::start(std::path::Path::new("/bin/sh"), &["-c".into(), "cat <&3 >&4".into()], |_, _, _, _| {}).unwrap();
        let mut seen = Seen::new();
        seen.used = Instant::now().checked_sub(used).unwrap();
        Arc::new(Browser { pipe, seen: Arc::new(Mutex::new(seen)), busy: Mutex::default() })
    }

    #[test]
    fn the_limit_of_a_call_ends_with_the_call() {
        let browser = browser(Duration::ZERO);
        let limit = browser.limit(Instant::now());
        assert!(browser.call("A", &json!({})).is_err());
        // The window has a thread of its own.
        thread::scope(|scope| scope.spawn(|| assert!(browser.call("A", &json!({})).is_ok())).join().unwrap());
        drop(limit);
        assert!(browser.call("A", &json!({})).is_ok());
    }

    #[test]
    fn a_new_browser_takes_the_place_of_one_that_rests() {
        let browsers = Browsers::default();
        for (bot, used) in [("b1", 30), ("b2", 20), ("b3", 10)] {
            browsers.open.lock().unwrap().insert(bot.into(), browser(Duration::from_secs(used)));
        }
        let open = || { let mut all: Vec<String> = browsers.open.lock().unwrap().keys().cloned().collect(); all.sort(); all };
        // Each bot thinks between two calls.
        assert!(browsers.make_room(&[], |_| true).is_err());
        assert!(browsers.make_room(&["b3".into()], |bot| bot != "b3").is_err());
        browsers.get("b2").unwrap().seen().used = Instant::now().checked_sub(REST * 2).unwrap();
        browsers.make_room(&[], |_| true).unwrap();
        assert_eq!(open(), ["b1", "b3"]);
        browsers.make_room(&[], |_| false).unwrap();
        assert_eq!(open(), ["b1", "b3"]);
    }

    #[test]
    fn a_control_ends_only_when_the_person_left_it_alone() {
        let browsers = Browsers::default();
        for (bot, used) in [("b1", CONTROL_LIMIT * 2), ("b2", IDLE * 2)] {
            let browser = browser(used);
            browser.seen().control = true;
            browsers.open.lock().unwrap().insert(bot.into(), browser);
        }
        assert_eq!(browsers.left_alone(), ["b1"]);
        browsers.close_idle();
        assert_eq!(browsers.open.lock().unwrap().len(), 2);
    }
}
