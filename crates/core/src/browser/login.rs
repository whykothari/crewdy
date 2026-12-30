//! The sign-ins that a bot asks for. The person types them in a box of the window, outside the chat. A value goes from the
//! window to the page, and only to the site that the person saw. It never goes in the chat, the activity log, an error, or a
//! result for the bot.

use super::{ASK_LIMIT, Browser, LOAD, LOGIN, key_named, policy};
use crate::api::{Crewdy, STATUS};
use crate::fetch::Address;
use crate::hash::sha256;
use crate::history::{self, cut};
use crate::platform::Sound;
use crate::redact::MASK;
use crate::state::{State, now};
use crate::turns::{Job, Lane};
use crate::{Result, audit, new_token, secrets, state_path};
use crewdy_protocol::Login;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// How long a sign-in waits for the person.
const WAIT_SECONDS: u64 = 30 * 60;
const TICK: Duration = Duration::from_millis(100);
const REASON_LIMIT: usize = 200;
/// A name or a password this short can be a part of any word, so hiding it would break the text of a page.
const HIDE_FROM: usize = 3;
/// The name of all saved sign-ins in the store. The ID of an app has no colon.
const STORE: &str = "crewdy:logins";

/// A typed value that no result may show. Crewdy keeps only what finds it again in a text, and not the value.
#[derive(Clone)]
pub(super) struct Hidden {
    size: usize,
    /// The sum of the bytes. It is quick to check at each place of a long page, before the hash.
    sum: usize,
    salt: String,
    hash: [u8; 32],
}

impl Hidden {
    fn new(value: &str) -> Result<Self> {
        let salt = new_token()?;
        Ok(Self { size: value.len(), sum: value.bytes().map(usize::from).sum(), hash: sha256(format!("{salt}{value}").as_bytes()), salt })
    }

    /// The text with the mask in each place of the value.
    pub(super) fn mask(&self, text: &str) -> String {
        let bytes = text.as_bytes();
        let sum_at = |at: usize| bytes.iter().skip(at).take(self.size).copied().map(usize::from).sum::<usize>();
        let (mut out, mut from, mut at, mut sum) = (String::new(), 0, 0, sum_at(0));
        while at + self.size <= bytes.len() {
            let found = (sum == self.sum).then(|| text.get(at..at + self.size)).flatten().filter(|part| sha256(format!("{}{part}", self.salt).as_bytes()) == self.hash);
            if found.is_some() {
                out += &text[from..at];
                out += MASK;
                at += self.size;
                (from, sum) = (at, sum_at(at));
            } else {
                sum = sum + bytes.get(at + self.size).copied().map_or(0, usize::from) - usize::from(bytes[at]);
                at += 1;
            }
        }
        out + &text[from..]
    }
}

#[derive(Clone, Copy, PartialEq)]
enum End {
    Done,
    Refused,
}

/// The sign-ins that wait now. They end with their turn.
#[derive(Default)]
pub struct Logins {
    waiting: Mutex<Vec<(i64, Login, Option<End>)>>,
    ended: Condvar,
    count: AtomicU64,
}

impl Logins {
    pub fn list(&self) -> Vec<Login> {
        self.waiting.lock().unwrap().iter().filter(|(_, _, end)| end.is_none()).map(|(_, login, _)| login.clone()).collect()
    }

    /// The question of a turn, also when it has its answer.
    fn of_turn(&self, turn: i64) -> Option<Login> {
        self.waiting.lock().unwrap().iter().find(|(known, ..)| *known == turn).map(|(_, login, _)| login.clone())
    }

    pub fn drop_turn(&self, turn: i64) {
        self.waiting.lock().unwrap().retain(|(known, ..)| *known != turn);
        self.ended.notify_all();
    }

    /// The same question of a turn, or a new one. True for a new one. A bot asks again to wait longer.
    fn add(&self, turn: i64, login: Login) -> (Login, bool) {
        let mut waiting = self.waiting.lock().unwrap();
        // The page can have gone on to the password, or to another form. A title can change by itself, such as one that counts.
        let form = |login: &Login| Login { id: String::new(), expires: 0, title: String::new(), reason: String::new(), saved: false, ..login.clone() };
        if let Some((_, old, _)) = waiting.iter().find(|(known, old, _)| *known == turn && form(old) == form(&login)) {
            return (old.clone(), false);
        }
        waiting.retain(|(known, ..)| *known != turn);
        let login = Login { id: format!("l{}", self.count.fetch_add(1, Ordering::Relaxed)), expires: now() + WAIT_SECONDS, ..login };
        waiting.push((turn, login.clone(), None));
        (login, true)
    }

    /// Waits for the person. None when the time is over and the question stays.
    fn wait(&self, id: &str, limit: Duration) -> Option<End> {
        let start = Instant::now();
        let mut waiting = self.waiting.lock().unwrap();
        loop {
            let Some(at) = waiting.iter().position(|(_, login, _)| login.id == id) else {
                return Some(End::Refused);
            };
            let late = (now() >= waiting[at].1.expires).then_some(End::Refused);
            if let Some(end) = waiting[at].2.or(late) {
                waiting.remove(at);
                return Some(end);
            }
            if start.elapsed() > limit {
                return None;
            }
            waiting = self.ended.wait_timeout(waiting, TICK).unwrap().0;
        }
    }

    fn end(&self, id: &str, end: End) {
        if let Some(login) = self.waiting.lock().unwrap().iter_mut().find(|(_, login, _)| login.id == id) {
            login.2 = Some(end);
        }
        self.ended.notify_all();
    }
}

/// A saved sign-in of one site. Crewdy can use it and never shows it.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    user: String,
    password: String,
}

fn saved(site: &str) -> Result<Option<Saved>> {
    let text = secrets::load(STORE)?.values.remove(site);
    text.map(|text| serde_json::from_str(&text).map_err(|_| "Crewdy cannot read this saved sign-in".into())).transpose()
}

/// Keeps a sign-in for one site. A site that asks in two steps gives its two parts one after the other.
fn save(site: &str, user: &str, password: &str) -> Result<()> {
    let old = saved(site)?.unwrap_or_default();
    let part = |new: &str, old: String| if new.is_empty() { old } else { new.to_string() };
    let mut all = secrets::load(STORE)?;
    all.values.insert(site.into(), serde_json::to_string(&Saved { user: part(user, old.user), password: part(password, old.password) })?);
    secrets::save(STORE, &all)
}

/// The sites with a saved sign-in.
pub fn saved_logins() -> Result<Vec<String>> {
    Ok(secrets::load(STORE)?.values.into_keys().collect())
}

pub fn forget_login(site: &str) -> Result<()> {
    let mut all = secrets::load(STORE)?;
    all.values.remove(site);
    if all.values.is_empty() { secrets::remove(STORE) } else { secrets::save(STORE, &all) }
}

impl Browser {
    /// What the sign-in form of the page asks for: the site, and whether it wants a name, a password, or a code.
    /// Crewdy fills in only a form that keeps the values out of the address and off a line that others can read. `local` lets
    /// a page of this computer do without https.
    fn login_form(&self, local: bool) -> Result<Login> {
        const BY_HAND: &str = "Ask the person to take the control of your browser when they want to sign in here.";
        let form = self.ask_page("login", &Value::Null)?;
        let has = |name: &str| form[name] == true;
        let text = |name: &str| form[name].as_str().unwrap_or_default().to_string();
        let mut login = Login { site: text("site"), page: text("page"), title: text("title"), button: text("button"), user: has("user"), password: has("password"), code: has("code"), ..Login::default() };
        if !login.user && !login.password && !login.code {
            return Err(format!("This page has no sign-in form that Crewdy can fill in. Open the sign-in page first. {BY_HAND}").into());
        }
        let secure = |address: &Address| address.scheme == "https" || (local && address.is_local());
        if !Address::parse(&login.site).is_ok_and(|address| secure(&address)) {
            return Err("This page is not secure (it has no https), so Crewdy signs in nobody there".into());
        }
        let action = text("action");
        if !action.is_empty() {
            let to = Address::parse(&action).ok().filter(secure).ok_or_else(|| format!("The form of this page sends the sign-in over a line that is not secure, so Crewdy does not fill it in. {BY_HAND}"))?;
            if to.origin() != login.site {
                login.sends_to = to.origin();
            }
        }
        if has("get") && (login.password || login.code) {
            return Err(format!("The form of this page puts the password in the web address, so Crewdy does not fill it in. {BY_HAND}").into());
        }
        if policy::login_kind(&login.button).is_some() {
            return Err(format!("The button of this form does more than a sign-in, so Crewdy does not fill it in. {BY_HAND}").into());
        }
        Ok(login)
    }

    /// Puts the values in the page and sends the form. The page script checks the site in the same step as it writes.
    fn sign_in(&self, shown: &Login, user: &str, password: &str, code: &str) -> Result<()> {
        {
            // A name that is too short to hide is no secret, and a password always is.
            let mut seen = self.seen();
            let secrets = [password, code].into_iter().filter(|value| !value.is_empty()).chain([user].into_iter().filter(|value| value.chars().count() > HIDE_FROM));
            for secret in secrets {
                for shape in policy::shapes(secret) {
                    seen.hidden.push(Hidden::new(&shape)?);
                }
            }
            // A short value can be a part of a longer one.
            seen.hidden.sort_by_key(|hidden| std::cmp::Reverse(hidden.size));
        }
        let done = self.ask_page("sign", &json!({"shown": shown, "user": user, "password": password, "code": code}));
        match done.as_ref().ok().and_then(Value::as_str) {
            Some("") => {}
            Some("moved") => return Err("The browser is on another site now, so Crewdy typed nothing".into()),
            _ => return Err("The page changed, so Crewdy typed nothing. Refuse this, and let the bot ask again.".into()),
        }
        self.start_step();
        self.key(&key_named("Enter").ok_or("Crewdy has no such key")?)?;
        self.settle(LOAD);
        Ok(())
    }
}

impl Crewdy {
    /// Asks the person to sign in on the open page of a bot.
    pub(super) fn request_login(&'static self, job: &Job, browser: &Browser, reason: &str, start: Instant) -> Result<String> {
        if job.lane == Lane::Background && self.host.screen_locked() {
            return Err("The person is away, so nobody can sign in now".into());
        }
        let form = browser.login_form(self.host.opens_local_pages());
        // The answer of an older call can have moved the page on, so that call goes first.
        let (login, new) = match form {
            Ok(form) => {
                let kept = saved(&form.site).ok().flatten().is_some_and(|saved| (!form.user || !saved.user.is_empty()) && (!form.password || !saved.password.is_empty()));
                let login = Login { chat: job.chat.clone(), bot: job.bot.clone(), reason: cut(reason, REASON_LIMIT), saved: kept && !form.code, ..form };
                self.logins.add(job.turn, login)
            }
            Err(error) => match self.logins.of_turn(job.turn) {
                Some(login) => (login, false),
                None => return Err(error),
            },
        };
        if new {
            let state = State::load(&state_path())?;
            let bot = state.bot(&job.bot).ok_or("This bot is not in the crew any more")?;
            let line = format!("{} asks you to sign in on {}", bot.name, login.site);
            self.show(STATUS, line.clone());
            self.notify(&job.chat, &line, "", "urgent");
            self.host.play(Sound::Wake);
        }
        history::set_status(&self.db, job.turn, "waiting")?;
        self.changed();
        let end = self.logins.wait(&login.id, ASK_LIMIT.saturating_sub(start.elapsed()));
        history::set_status(&self.db, job.turn, "working")?;
        let Some(end) = end else {
            return Err(format!("The person did not sign in yet. Call {LOGIN} again with the same input to wait longer.").into());
        };
        let done = end == End::Done;
        self.gateway.set_who(job.turn, LOGIN, ("you", done));
        if !done {
            return Err("The person did not sign in. Do not ask again for this site now.".into());
        }
        self.after(job, browser, "The person signed in. You do not get what they typed. Check that it worked.")
    }

    /// The person's answer to a sign-in: what they typed, the saved one, or no.
    pub(crate) fn answer_login(&self, args: &Value) -> Result<()> {
        // An error of serde quotes the value, so this reads each one by hand.
        let text = |name: &str| args[name].as_str().unwrap_or_default();
        let login = self.logins.list().into_iter().find(|login| login.id == text("id")).ok_or("This sign-in does not wait any more")?;
        let log = |result: &str| audit::write(&self.db, &audit::Event { bot: &login.bot, tool: LOGIN, kind: "decision", input: &login.site, result, who: "you" });
        if args["refuse"] == true {
            self.logins.end(&login.id, End::Refused);
            log("refused")?;
            self.changed();
            return Ok(());
        }
        // The person used the browser itself to sign in.
        if args["by_hand"] == true {
            self.logins.end(&login.id, End::Done);
            log("signed in by hand")?;
            self.changed();
            return Ok(());
        }
        let kept = if args["use_saved"] == true { Some(saved(&login.site)?.ok_or("Crewdy has no saved sign-in for this site")?) } else { None };
        let (user, password, code) = kept.as_ref().map_or_else(|| (text("user"), text("password"), text("code")), |kept| (kept.user.as_str(), kept.password.as_str(), ""));
        let only = |wanted: bool, value: &str| if wanted { value.to_string() } else { String::new() };
        let (user, password, code) = (only(login.user, user), only(login.password, password), only(login.code, code));
        if (login.password && password.is_empty()) || (login.code && code.is_empty()) || (login.user && !login.password && user.is_empty()) {
            return Err("Fill in the boxes first".into());
        }
        let browser = self.browsers.get(&login.bot).ok_or("The browser of this bot closed. Refuse this, and let the bot ask again.")?;
        browser.sign_in(&login, &user, &password, &code)?;
        self.logins.end(&login.id, End::Done);
        log("signed in")?;
        self.changed();
        if args["save"] == true && !login.code {
            save(&login.site, &user, &password).map_err(|error| format!("Crewdy signed in, and could not save it: {error}"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(site: &str) -> Login {
        Login { site: site.into(), user: true, password: true, ..Login::default() }
    }

    #[test]
    fn a_typed_value_is_hidden_and_not_kept() {
        let hidden = Hidden::new("wint€r").unwrap();
        assert_eq!(hidden.mask("wint€r, a wint€rwint€r and €retniw wint€"), format!("{MASK}, a {MASK}{MASK} and €retniw wint€"));
        // A form with GET would write this one as "a+b%7E" in the address.
        let text = policy::shapes("a b~").iter().fold("x?p=a+b%7E&q=a%20b~ a b~".to_string(), |text, shape| Hidden::new(shape).unwrap().mask(&text));
        assert_eq!(text, format!("x?p={MASK}&q={MASK} {MASK}"));
        assert_eq!((hidden.mask(""), hidden.mask("win"), hidden.mask("€€ wint€r")), (String::new(), "win".into(), format!("€€ {MASK}")));
    }

    #[test]
    fn a_sign_in_waits_for_one_turn_and_ends_once() {
        let logins = Logins::default();
        let (first, new) = logins.add(1, login("https://a.example"));
        assert!(new && !logins.add(1, login("https://a.example")).1);
        assert!(logins.wait(&first.id, Duration::ZERO).is_none());
        logins.end(&first.id, End::Done);
        assert!(logins.list().is_empty());
        assert!(logins.wait(&first.id, Duration::ZERO) == Some(End::Done));
        let (second, _) = logins.add(2, login("https://a.example"));
        // The same site can show another form, such as one that deletes the account.
        assert!(logins.add(3, Login { button: "Sign in".into(), ..login("https://a.example") }).1);
        assert!(logins.add(3, Login { button: "Delete".into(), ..login("https://a.example") }).1);
        assert!(!logins.add(3, Login { button: "Delete".into(), title: "(1) Shop".into(), ..login("https://a.example") }).1);
        // Another page of the same turn takes the place of the first question.
        let (third, new) = logins.add(2, Login { user: false, ..login("https://a.example") });
        assert!(new && logins.wait(&second.id, Duration::ZERO) == Some(End::Refused));
        logins.drop_turn(2);
        assert!(logins.wait(&third.id, Duration::ZERO) == Some(End::Refused));
    }
}
