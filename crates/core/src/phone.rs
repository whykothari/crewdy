//! Messages from the person's phone, through a Telegram bot that the person made. Crewdy asks Telegram for new messages, so
//! nothing on this computer opens to the internet. Only one account can write: the one that sent the code of Crewdy.
//! Telegram can read the messages. An action that needs a yes gets it only in Crewdy.

use crate::api::Crewdy;
use crate::db::Db;
use crate::harness::Stop;
use crate::redact::redact;
use crate::secrets::{self, Secrets};
use crate::state::{Bot, State, now};
use crate::web::{self, Request};
use crate::{Result, audit, history, state_path};
use crewdy_protocol::Phone;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// `Exchange::origin` of a turn that came from the phone. The words are the person's own, but Crewdy learns nothing from them,
/// because a stolen phone can write too.
pub const ORIGIN: &str = "phone";
/// The name of the key in the Keychain. The ID of an app has no colon, so no app gets it.
const SECRET: &str = "crewdy:phone";
const KEY: &str = "key";
/// Telegram answers as soon as a message comes, and after this time with none.
const POLL_SECONDS: u64 = 25;
const CALL_SECONDS: u64 = 20;
const IDLE: Duration = Duration::from_secs(1);
const FIRST_WAIT: Duration = Duration::from_secs(3);
const LONGEST_WAIT: Duration = Duration::from_secs(60);
const CODE_TIME: Duration = Duration::from_secs(10 * 60);
const WRONG_CODES: u32 = 5;
/// Letters and digits that nobody mixes up.
const CODE_LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
/// Telegram takes 4096 UTF-16 units in one message.
const PART: usize = 4_000;
/// A longer answer is easier to read in Crewdy.
const PARTS: usize = 5;
const SEND_TRIES: u32 = 3;
/// The longest that Telegram can make Crewdy wait after too many messages.
const LONGEST_PAUSE: u64 = 60;
/// Telegram keeps a message for a day. After this time the person may not want its work any more.
const OLD: u64 = 60 * 60;
/// How far the clock of this computer can be from the one of Telegram.
const CLOCKS: u64 = 60;
const GONE: &str = "The phone cannot write to the bots any more";

struct Pairing {
    code: String,
    made: Instant,
    /// The time of day of `made`, for the messages that are older than the code.
    time: u64,
    wrong: u32,
}

/// Why messages do not come, and why they do not go.
#[derive(Default)]
struct Problems {
    read: String,
    write: String,
}

enum Outgoing {
    Text(String),
    /// Two eyes on this message say that the bot has it.
    Taken(i64),
}

/// What Crewdy knows about the phone while it runs.
#[derive(Default)]
pub struct PhoneLine {
    key: Mutex<Option<String>>,
    pairing: Mutex<Option<Pairing>>,
    problems: Mutex<Problems>,
    /// Ends the open question to Telegram.
    stop: Mutex<Arc<Stop>>,
    /// Held while Crewdy takes one message or changes the link, so a message of an old link never reaches the new one.
    change: Mutex<()>,
    /// What goes to the phone, in order. One thread sends it, so no turn waits for Telegram.
    outbox: Mutex<VecDeque<Outgoing>>,
    more: Condvar,
}

struct Link {
    /// The name of the Telegram bot.
    name: String,
    /// The Telegram account of the person. 0 before the code came.
    person: i64,
    person_name: String,
    /// The last message that Crewdy took.
    seen: i64,
    /// The bot that gets a message with no name.
    bot: String,
    notices: bool,
}

fn link(db: &Db) -> Result<Option<Link>> {
    let row = |row: &rusqlite::Row| {
        Ok(Link { name: row.get(0)?, person: row.get(1)?, person_name: row.get(2)?, seen: row.get(3)?, bot: row.get(4)?, notices: row.get(5)? })
    };
    Ok(db.conn().query_row("SELECT name, person, person_name, seen, bot, notices FROM phone", [], row).optional()?)
}

/// Changes one column of the link. The name comes only from this file.
fn set(db: &Db, column: &str, value: impl rusqlite::ToSql) -> Result<()> {
    db.conn().execute(&format!("UPDATE phone SET {column} = ?"), [value])?;
    Ok(())
}

/// The turns from the phone that did not end yet, with their bots.
pub fn open_turns(db: &Db) -> Result<Vec<(i64, String)>> {
    let conn = db.conn();
    let mut query = conn.prepare(&format!("SELECT id, bot FROM turns WHERE origin = ? AND status IN {}", history::OPEN))?;
    Ok(query.query_map([ORIGIN], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
}

/// A key looks like `123456:ABC…`. It goes into an address, so nothing else may be in it.
fn is_key(key: &str) -> bool {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-';
    key.split_once(':').is_some_and(|(id, rest)| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()) && rest.len() >= 30 && rest.bytes().all(plain))
}

fn new_code() -> Result<String> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).map_err(|error| error.to_string())?;
    let letters: String = bytes.iter().map(|byte| char::from(CODE_LETTERS[usize::from(byte % 32)])).collect();
    Ok(format!("{}-{}", &letters[..4], &letters[4..]))
}

/// What a message of Telegram holds, when a person wrote it in a chat of their own with the bot.
#[derive(Debug, PartialEq)]
struct Message {
    person: i64,
    name: String,
    id: i64,
    time: u64,
    /// None for a picture, a voice message, or a text that someone else wrote.
    text: Option<String>,
}

fn read(message: &Value) -> Option<Message> {
    let person = message["from"]["id"].as_i64()?;
    let own = message["chat"]["type"] == "private" && message["chat"]["id"].as_i64() == Some(person) && message["from"]["is_bot"] != true;
    let theirs = ["forward_origin", "forward_date", "via_bot"].iter().any(|key| !message[key].is_null());
    let text = message["text"].as_str().map(str::trim).filter(|text| !text.is_empty() && !theirs);
    own.then(|| Message {
        person,
        name: message["from"]["first_name"].as_str().unwrap_or("You").chars().take(40).collect(),
        id: message["message_id"].as_i64().unwrap_or_default(),
        time: message["date"].as_u64().unwrap_or_default(),
        text: text.map(String::from),
    })
}

/// The bot that a message names at its start, as in "Nova, …", "Nova: …", or "@Nova …", and the rest of the message. A name
/// with no mark counts only alone, because a name can be a normal word.
fn named<'a, 'b>(text: &'a str, bots: &'b [Bot]) -> Option<(&'b Bot, &'a str)> {
    let (plain, at) = text.strip_prefix('@').map_or((text, false), |rest| (rest, true));
    let mut bots: Vec<&Bot> = bots.iter().collect();
    bots.sort_by_key(|bot| std::cmp::Reverse(bot.name.len()));
    bots.into_iter().find_map(|bot| {
        let rest = plain.get(..bot.name.len()).filter(|start| start.eq_ignore_ascii_case(&bot.name)).map(|_| &plain[bot.name.len()..])?;
        let marked = rest.starts_with([',', ':']) || (at && !rest.starts_with(char::is_alphanumeric));
        (rest.is_empty() || marked).then(|| (bot, rest.trim_start_matches([',', ':', ' ']).trim()))
    })
}

/// A text in parts that Telegram takes, with each cut at a line or a word.
fn parts(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        let mut units = 0;
        let end = rest.char_indices().find(|(_, letter)| { units += letter.len_utf16(); units > PART }).map_or(rest.len(), |(at, _)| at);
        let cut = if end == rest.len() { end } else { rest[..end].rfind('\n').or_else(|| rest[..end].rfind(' ')).filter(|at| *at > 0).unwrap_or(end) };
        parts.push(rest[..cut].trim_end().to_string());
        rest = rest[cut..].trim_start();
        if parts.len() == PARTS && !rest.is_empty() {
            parts.push("The rest is in Crewdy.".into());
            break;
        }
    }
    parts
}

/// How a call to Telegram failed, with no key in the text.
fn why(status: u16, answer: &Value) -> String {
    match status {
        401 | 404 => "Telegram does not know this key. Copy it again from @BotFather.".into(),
        409 => "Another program reads the messages of this Telegram bot. Make a bot that only Crewdy uses.".into(),
        _ => format!("Telegram said: {}", answer["description"].as_str().unwrap_or("nothing that Crewdy knows")),
    }
}

impl Crewdy {
    fn telegram(&self, key: &str, method: &str, input: &Value, seconds: u64, stop: Option<&Stop>) -> Result<Value> {
        let url = format!("{}/bot{key}/{method}", self.host.telegram());
        let headers = vec![("Content-Type".into(), "application/json".into())];
        let request = Request { url: &url, headers, body: Some(input.to_string()), seconds, stop, ..Request::default() };
        // The error of curl means nothing to the person, and it can hold the key.
        let answer = web::send(&request, &mut |_| false).map_err(|_| "Crewdy cannot reach Telegram. Check your internet.")?;
        let mut value: Value = serde_json::from_str(&answer.body).unwrap_or_default();
        if answer.status == 429 {
            thread::sleep(Duration::from_secs(value["parameters"]["retry_after"].as_u64().unwrap_or_default().min(LONGEST_PAUSE)));
        }
        if value["ok"] == true { Ok(value["result"].take()) } else { Err(why(answer.status, &value).into()) }
    }

    fn phone_key(&self) -> Result<String> {
        let mut known = self.phone.key.lock().unwrap();
        if known.is_none() {
            *known = secrets::load(SECRET)?.values.remove(KEY);
        }
        Ok(known.clone().ok_or("Crewdy has no key for Telegram. Connect it again.")?)
    }

    pub(crate) fn phone_view(&self) -> Result<Phone> {
        let Some(link) = link(&self.db)? else { return Ok(Phone::default()) };
        let code = self.phone.pairing.lock().unwrap().as_ref().filter(|pairing| pairing.made.elapsed() < CODE_TIME).map(|pairing| pairing.code.clone());
        let problem = {
            let problems = self.phone.problems.lock().unwrap();
            if problems.read.is_empty() { problems.write.clone() } else { problems.read.clone() }
        };
        Ok(Phone { name: link.name, person: link.person_name, code: code.unwrap_or_default(), problem, notices: link.notices })
    }

    /// Writes a change of the link in the activity log.
    fn log_phone(&self, what: &str, who: &str) -> Result<()> {
        audit::write(&self.db, &audit::Event { bot: "", tool: "Telegram", kind: "result", input: what, result: "done", who })
    }

    /// Ends the open question, and each turn that came from the phone and did not end yet.
    fn cut_phone(&self) -> Result<()> {
        self.phone.stop.lock().unwrap().stop();
        let turns = open_turns(&self.db)?;
        self.drop_jobs(|job| turns.iter().any(|(turn, _)| *turn == job.turn), GONE);
        Ok(())
    }

    /// Takes the key of a Telegram bot, when Telegram knows it, and makes the first code.
    pub(crate) fn connect_phone(&self, key: &str) -> Result<()> {
        let key = key.trim();
        if !is_key(key) {
            return Err("This is not a key of a Telegram bot. It looks like 123456:ABC-DEF…".into());
        }
        let me = self.telegram(key, "getMe", &json!({}), CALL_SECONDS, None)?;
        let name = me["username"].as_str().ok_or("Telegram gave no name for this bot")?;
        let _change = self.phone.change.lock().unwrap();
        self.unlink()?;
        secrets::save(SECRET, &Secrets { values: [(KEY.to_string(), key.to_string())].into(), ..Secrets::default() })?;
        *self.phone.key.lock().unwrap() = Some(key.into());
        self.db.conn().execute("INSERT INTO phone (id, name) VALUES (1, ?)", [name])?;
        self.log_phone("Connect a Telegram bot", "you")?;
        self.make_code()
    }

    /// A new code, which one account can use once. The account from before ends.
    pub(crate) fn new_phone_code(&self) -> Result<()> {
        let _change = self.phone.change.lock().unwrap();
        self.log_phone("Make a new code for a phone", "you")?;
        self.make_code()
    }

    fn make_code(&self) -> Result<()> {
        self.db.conn().execute("UPDATE phone SET person = 0, person_name = ''", [])?;
        *self.phone.pairing.lock().unwrap() = Some(Pairing { code: new_code()?, made: Instant::now(), time: now(), wrong: 0 });
        self.cut_phone()?;
        *self.phone.problems.lock().unwrap() = Problems::default();
        self.changed();
        Ok(())
    }

    pub(crate) fn set_phone_notices(&self, on: bool) -> Result<()> {
        set(&self.db, "notices", on)?;
        self.changed();
        Ok(())
    }

    /// Ends the access of the phone at once.
    pub(crate) fn remove_phone(&self) -> Result<()> {
        let _change = self.phone.change.lock().unwrap();
        self.unlink()?;
        self.log_phone("Remove the phone", "you")
    }

    fn unlink(&self) -> Result<()> {
        self.db.conn().execute("DELETE FROM phone", [])?;
        self.cut_phone()?;
        *self.phone.pairing.lock().unwrap() = None;
        *self.phone.key.lock().unwrap() = None;
        *self.phone.problems.lock().unwrap() = Problems::default();
        secrets::remove(SECRET)?;
        self.changed();
        Ok(())
    }

    /// Asks Telegram for new messages, for as long as Crewdy runs.
    pub(crate) fn keep_phone(&'static self) {
        let mut wait = FIRST_WAIT;
        loop {
            let problem = match self.read_phone() {
                Ok(true) => {
                    wait = FIRST_WAIT;
                    String::new()
                }
                Ok(false) => {
                    thread::sleep(IDLE);
                    continue;
                }
                Err(error) => error.to_string(),
            };
            // The person changed the link while Crewdy asked, so the answer means nothing.
            if self.phone.stop.lock().unwrap().is_stopped() {
                thread::sleep(IDLE);
                continue;
            }
            let failed = !problem.is_empty();
            self.set_problem(|problems| &mut problems.read, problem);
            if failed {
                thread::sleep(wait);
                wait = (wait * 2).min(LONGEST_WAIT);
            }
        }
    }

    /// Reads the new messages once. False when no phone can write.
    fn read_phone(&'static self) -> Result<bool> {
        let (link, key, stop) = {
            let _change = self.phone.change.lock().unwrap();
            let Some(link) = link(&self.db)? else { return Ok(false) };
            if link.person == 0 && !self.has_code() {
                return Ok(false);
            }
            let stop = Arc::new(Stop::default());
            *self.phone.stop.lock().unwrap() = stop.clone();
            (link, self.phone_key()?, stop)
        };
        let ask = json!({"offset": link.seen + 1, "timeout": POLL_SECONDS, "allowed_updates": ["message"]});
        let found = self.telegram(&key, "getUpdates", &ask, POLL_SECONDS + CALL_SECONDS, Some(&stop))?;
        for update in found.as_array().into_iter().flatten() {
            let _change = self.phone.change.lock().unwrap();
            if stop.is_stopped() {
                break;
            }
            // Saved first, so a crash never runs the same message two times.
            set(&self.db, "seen", update["update_id"].as_i64().unwrap_or(link.seen))?;
            if let Some(message) = read(&update["message"]) {
                self.take_message(message)?;
            }
        }
        Ok(true)
    }

    /// Whether a code waits for the phone. The window shows an old code no more.
    fn has_code(&self) -> bool {
        let mut pairing = self.phone.pairing.lock().unwrap();
        let old = pairing.take_if(|pairing| pairing.made.elapsed() >= CODE_TIME).is_some();
        let has = pairing.is_some();
        drop(pairing);
        if old {
            self.changed();
        }
        has
    }

    fn take_message(&'static self, message: Message) -> Result<()> {
        let Some(link) = link(&self.db)? else { return Ok(()) };
        if link.person == 0 {
            return self.pair(&message);
        }
        // Nobody else gets an answer, so a stranger does not learn what this bot is.
        if message.person != link.person {
            return Ok(());
        }
        let Some(text) = message.text else {
            self.tell_phone("Crewdy reads only text that you write yourself. It takes no pictures, voice messages, or forwarded messages yet.".into());
            return Ok(());
        };
        if message.time + OLD < now() {
            let start: String = text.chars().take(60).collect();
            self.tell_phone(format!("Crewdy was closed when you wrote “{start}”. Send it again if you still want it."));
            return Ok(());
        }
        let state = State::load(&state_path())?;
        let bots: Vec<Bot> = state.sidebar_order().into_iter().cloned().collect();
        let (bot, rest) = match named(&text, &bots) {
            Some(found) => found,
            None => match bots.iter().find(|bot| bot.id == link.bot).or(bots.first()) {
                Some(bot) => (bot, text.as_str()),
                None => {
                    self.tell_phone("You have no bots yet. Add one in Crewdy.".into());
                    return Ok(());
                }
            },
        };
        set(&self.db, "bot", &bot.id)?;
        match rest {
            _ if rest == "/bots" || rest.split(' ').next() == Some("/start") => {
                let names: Vec<&str> = bots.iter().map(|bot| bot.name.as_str()).collect();
                self.tell_phone(format!("Your bots: {}. {} gets your next message. To choose another one, start with its name, as in “{}, …”. Send /stop to stop its work.", names.join(", "), bot.name, bot.name));
            }
            "/stop" => {
                self.stop_turn(&bot.id);
                self.tell_phone(format!("{} stopped.", bot.name));
            }
            "" => self.tell_phone(format!("{} gets your next message.", bot.name)),
            _ => match self.deliver_from(ORIGIN, &bot.id, rest, &[]) {
                Ok(()) => self.to_phone(Outgoing::Taken(message.id)),
                Err(error) => self.tell_phone(error.to_string()),
            },
        }
        Ok(())
    }

    /// Links the account that sends the right code.
    fn pair(&self, message: &Message) -> Result<()> {
        let mut pairing = self.phone.pairing.lock().unwrap();
        // Texts from before the code are no tries.
        let open = pairing.as_mut().filter(|pairing| pairing.made.elapsed() < CODE_TIME && message.time + CLOCKS >= pairing.time);
        let Some(open) = open else { return Ok(()) };
        let text = message.text.as_deref().unwrap_or_default();
        let letters = |text: &str| text.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_uppercase();
        let sent = letters(text.strip_prefix("/start").unwrap_or(text));
        // "/start" alone is what Telegram sends when the person opens the chat.
        if sent.is_empty() {
            return Ok(());
        }
        if sent != letters(&open.code) {
            open.wrong += 1;
            if open.wrong >= WRONG_CODES {
                *pairing = None;
                drop(pairing);
                self.phone.problems.lock().unwrap().write = "Someone sent too many wrong codes. Make a new code.".into();
                self.changed();
            }
            return Ok(());
        }
        *pairing = None;
        drop(pairing);
        self.db.conn().execute("UPDATE phone SET person = ?, person_name = ?", params![message.person, message.name])?;
        self.log_phone("Link a phone", &message.name)?;
        self.changed();
        self.tell_phone("This phone can now write to your bots. They answer while your computer is awake and Crewdy is open. A step that needs your approval waits in Crewdy. Send /bots to see your bots.".into());
        Ok(())
    }

    fn to_phone(&self, message: Outgoing) {
        self.phone.outbox.lock().unwrap().push_back(message);
        self.phone.more.notify_one();
    }

    fn tell_phone(&self, text: String) {
        // A control character would stop the whole message.
        let text = redact(&text).chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect();
        self.to_phone(Outgoing::Text(text));
    }

    /// Sends what goes to the phone, for as long as Crewdy runs.
    pub(crate) fn keep_writing(&'static self) {
        loop {
            let message = {
                let mut outbox = self.phone.outbox.lock().unwrap();
                loop {
                    if let Some(message) = outbox.pop_front() {
                        break message;
                    }
                    outbox = self.phone.more.wait(outbox).unwrap();
                }
            };
            let problem = self.write_phone(&message).err().map_or(String::new(), |error| format!("Crewdy could not write to your phone. {error}"));
            self.set_problem(|problems| &mut problems.write, problem);
        }
    }

    fn set_problem(&self, which: impl Fn(&mut Problems) -> &mut String, problem: String) {
        let old = std::mem::replace(which(&mut self.phone.problems.lock().unwrap()), problem.clone());
        if old != problem {
            self.changed();
        }
    }

    fn write_phone(&self, message: &Outgoing) -> Result<()> {
        let Some(person) = link(&self.db)?.map(|link| link.person).filter(|person| *person != 0) else { return Ok(()) };
        let key = self.phone_key()?;
        match message {
            Outgoing::Taken(id) => {
                let input = json!({"chat_id": person, "message_id": id, "reaction": [{"type": "emoji", "emoji": "👀"}]});
                self.telegram(&key, "setMessageReaction", &input, CALL_SECONDS, None).map(drop)
            }
            Outgoing::Text(text) => parts(text).into_iter().try_for_each(|part| {
                // Telegram opens each link of a message to show a picture of it, so that is off.
                let input = json!({"chat_id": person, "text": part, "link_preview_options": {"is_disabled": true}});
                let mut tries = 1;
                while let Err(error) = self.telegram(&key, "sendMessage", &input, CALL_SECONDS, None) {
                    if tries == SEND_TRIES {
                        return Err(error);
                    }
                    tries += 1;
                    thread::sleep(FIRST_WAIT);
                }
                Ok(())
            }),
        }
    }

    /// Whether the person asked for this turn on the phone.
    pub(crate) fn is_from_phone(&self, turn: i64) -> bool {
        history::origin(&self.db, turn).is_ok_and(|origin| origin == ORIGIN)
    }

    /// Sends the end of a turn to the phone, when the turn came from there.
    pub(crate) fn answer_phone(&self, turn: i64, answer: &str, error: &str) {
        if !self.is_from_phone(turn) {
            return;
        }
        let name = history::turn(&self.db, turn).map(|(_, turn)| self.name_of(&turn.bot)).unwrap_or_default();
        self.tell_phone(if error.is_empty() { format!("{name}: {answer}") } else { format!("{name} could not finish. {error}") });
    }

    /// Says on the phone that something waits in Crewdy: for a turn from there, or for each one when the person wants that.
    /// Telegram can read it, so it has only the kind of the action.
    pub(crate) fn ask_on_phone(&self, turn: i64, bot: &str, kind: Option<&str>) {
        if self.is_from_phone(turn) || self.phone_gets_notices() {
            let what = match kind {
                Some("delete") => "to delete something",
                Some("message") => "to send a message",
                Some("money") => "for something with money",
                Some("password") => "for something with a password",
                _ => "for its next step",
            };
            self.tell_phone(format!("{bot} needs your approval in Crewdy {what}."));
        }
    }

    /// Says on the phone that a crash or a quit cut off its turns.
    pub(crate) fn tell_cut_off(&self, turns: &[(i64, String)]) {
        for (_, bot) in turns {
            self.tell_phone(format!("Crewdy closed before {} could answer. Send your message again.", self.name_of(bot)));
        }
    }

    pub(crate) fn notice_on_phone(&self, bot: &str, text: &str) {
        if self.phone_gets_notices() {
            self.tell_phone(format!("{bot}: {text}"));
        }
    }

    fn phone_gets_notices(&self) -> bool {
        link(&self.db).ok().flatten().is_some_and(|link| link.notices && link.person != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bots(names: &[&str]) -> Vec<Bot> {
        names.iter().map(|name| Bot::new(&name.to_lowercase(), name, "stub")).collect()
    }

    #[test]
    fn only_a_text_that_the_person_wrote_in_their_own_chat_counts() {
        let sent = |change: Value| {
            let mut message = json!({"message_id": 7, "date": 9, "from": {"id": 5, "is_bot": false, "first_name": "Sam"}, "chat": {"id": 5, "type": "private"}, "text": " hi "});
            message.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
            read(&message)
        };
        assert_eq!(sent(json!({})), Some(Message { person: 5, name: "Sam".into(), id: 7, time: 9, text: Some("hi".into()) }));
        for other in [
            json!({"chat": {"id": -9, "type": "group"}}),
            json!({"chat": {"id": 6, "type": "private"}}),
            json!({"from": {"id": 5, "is_bot": true}}),
            json!({"from": null}),
        ] {
            assert_eq!(sent(other.clone()), None, "{other}");
        }
        for no_words in [json!({"text": null}), json!({"text": "  "}), json!({"forward_origin": {"type": "user"}}), json!({"via_bot": {"id": 1}})] {
            assert_eq!(sent(no_words.clone()).unwrap().text, None, "{no_words}");
        }
    }

    #[test]
    fn a_name_with_a_mark_picks_the_bot() {
        let bots = bots(&["Will", "Nova", "Nova Two"]);
        let found = |text| named(text, &bots).map(|(bot, rest)| (bot.name.as_str(), rest));
        assert_eq!(found("nova, what is new?"), Some(("Nova", "what is new?")));
        assert_eq!(found("Nova two: hi"), Some(("Nova Two", "hi")));
        assert_eq!(found("@Nova hi"), Some(("Nova", "hi")));
        assert_eq!(found("Nova"), Some(("Nova", "")));
        for text in ["Will it rain?", "Novation, hi", "@Novation hi", "hi Nova", "", "né"] {
            assert_eq!(found(text), None, "{text}");
        }
    }

    #[test]
    fn a_long_answer_comes_in_parts_that_telegram_takes() {
        assert_eq!(parts("  hi "), ["hi"]);
        assert!(parts("").is_empty());
        let words = "word ".repeat(1_500);
        assert_eq!(parts(&words).join(" "), words.trim());
        let long = parts(&"😀".repeat(50_000));
        assert_eq!((long.len(), long.last().unwrap().as_str()), (PARTS + 1, "The rest is in Crewdy."));
        assert!(long.iter().chain(&parts(&words)).all(|part| part.encode_utf16().count() <= 4_096));
    }

    #[test]
    fn a_key_cannot_change_the_address() {
        let good = format!("123456:{}", "Ab-_9".repeat(7));
        assert!(is_key(&good));
        for bad in ["", "123456", "abc:def", &good.replace(':', "/"), &format!("{good}/../x"), &format!("{good}?a=b"), &format!("{good}\n")] {
            assert!(!is_key(bad), "{bad}");
        }
    }

    #[test]
    fn a_code_is_new_each_time_and_easy_to_read() {
        let (one, two) = (new_code().unwrap(), new_code().unwrap());
        assert_ne!(one, two);
        assert!(one.len() == 9 && !one.contains(['0', 'O', '1', 'I']));
    }
}
