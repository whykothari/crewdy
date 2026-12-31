//! Every turn of every chat, with its tool calls, in crewdy.db. Text goes through `redact` before it is saved, so
//! the file holds no known key or token.

use crate::{Result, files, harness, ideas, outside, side};
use crate::db::Db;
use crate::redact::redact;
use crate::state::now;
use crewdy_protocol::{Exchange, Hit, PAGE_SIZE, Tokens, ToolCall};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

/// The longest tool result that the history keeps.
const OUTPUT_LIMIT: usize = 8_000;
/// The mark in the database file after the chats of an older Crewdy came in.
const IMPORTED: i32 = 1;
const HITS: usize = 50;
/// The characters around a word that search shows.
const HIT_BEFORE: usize = 40;
const HIT_LENGTH: usize = 160;
const COLUMNS: &str =
    "id, bot, time, prompt, answer, choices, answered, status, error, origin, harness, model, tokens_in, tokens_out";

/// These are not talk: a line from Crewdy, and a run of a routine that had nothing to report.
const SILENT: &str = "('note', 'quiet')";
/// A turn that can still change. After a restart none of these runs any more.
pub const OPEN: &str = "('queued', 'working', 'waiting', 'paused')";

/// What an agent's own session knows about a chat.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub id: String,
    /// The last turn that the session has seen. Newer turns go to it as a handoff.
    pub seen: i64,
    /// The instructions that the session got. A change goes to it as a note.
    pub profile: String,
}

/// How a turn ended.
#[derive(Clone, Debug, Default)]
pub struct Ending<'a> {
    pub answer: &'a str,
    pub choices: &'a [String],
    pub status: &'a str,
    pub error: &'a str,
    pub harness: &'a str,
    pub model: &'a str,
    pub tokens: Option<Tokens>,
}

fn exchange(row: &Row) -> rusqlite::Result<Exchange> {
    let choices: String = row.get(5)?;
    let (input, output): (Option<u64>, Option<u64>) = (row.get(12)?, row.get(13)?);
    Ok(Exchange {
        id: row.get(0)?,
        bot: row.get(1)?,
        time: row.get(2)?,
        prompt: row.get(3)?,
        answer: row.get(4)?,
        choices: serde_json::from_str(&choices).unwrap_or_default(),
        answered: row.get(6)?,
        status: row.get(7)?,
        error: row.get(8)?,
        origin: outside::shown(row.get(9)?),
        harness: row.get(10)?,
        model: row.get(11)?,
        tokens: input.zip(output).map(|(input, output)| Tokens { input, output }),
        ..Exchange::default()
    })
}

fn calls(conn: &Connection, turn: i64) -> Result<Vec<ToolCall>> {
    let mut query =
        conn.prepare("SELECT id, name, input, output, status, who FROM calls WHERE turn = ? ORDER BY rowid")?;
    let rows = query.query_map([turn], |row| {
        Ok(ToolCall {
            id: row.get(0)?,
            name: row.get(1)?,
            input: row.get(2)?,
            output: row.get(3)?,
            status: row.get(4)?,
            who: row.get(5)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Adds the tool calls and the files of each turn.
fn with_calls(conn: &Connection, mut turns: Vec<Exchange>) -> Result<Vec<Exchange>> {
    for turn in &mut turns {
        turn.calls = calls(conn, turn.id)?;
        (turn.attached, turn.made) = files::of_turn(conn, turn.id)?;
    }
    Ok(turns)
}

/// Cuts a long text and says so.
pub fn cut(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}\n… (cut here, {} characters in all)", &text[..end], text.chars().count()),
        None => text.into(),
    }
}

/// Who wrote a prompt when it was not the person: this bot, another bot, or an agent outside Crewdy.
pub fn author(origin: &str, name_of: impl Fn(&str) -> String) -> Option<String> {
    if origin == ideas::ORIGIN {
        return Some(ideas::AUTHOR.into());
    }
    let bot = origin.strip_prefix("bot:").map(name_of);
    bot.or_else(|| origin.strip_prefix(outside::ORIGIN).map(|name| format!("{name} (outside Crewdy)")))
}

/// The name over a prompt when a person reads the chat. `person` is the name of the person.
pub fn sender(origin: &str, person: &str, name_of: impl Fn(&str) -> String) -> String {
    let own = if origin.starts_with("routine:") { "Routine" } else { person };
    author(origin, name_of).unwrap_or_else(|| own.into())
}

/// Who asked for a turn, as the database has it.
pub fn origin(db: &Db, turn: i64) -> Result<String> {
    Ok(db.conn().query_row("SELECT origin FROM turns WHERE id = ?", [turn], |row| row.get(0))?)
}

/// Saves a prompt, and returns the ID of its turn.
pub fn add(db: &Db, chat: &str, bot: &str, origin: &str, prompt: &str, status: &str) -> Result<i64> {
    insert(&db.conn(), chat, bot, origin, prompt, status)
}

/// The same as `add`, for a save with more parts.
pub fn insert(conn: &Connection, chat: &str, bot: &str, origin: &str, prompt: &str, status: &str) -> Result<i64> {
    conn.execute(
        "INSERT INTO turns (chat, bot, time, prompt, origin, status) VALUES (?, ?, ?, ?, ?, ?)",
        params![chat, bot, now(), redact(prompt), origin, status],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Adds a line from Crewdy to a chat, such as "Switched to Codex".
pub fn note(db: &Db, chat: &str, bot: &str, text: &str) -> Result<()> {
    db.conn().execute(
        "INSERT INTO turns (chat, bot, time, prompt, answer, answered, origin, status)
         VALUES (?, ?, ?, '', ?, ?, 'crewdy', 'note')",
        params![chat, bot, now(), text, now()],
    )?;
    Ok(())
}

/// A turn that ended keeps its status, because a tool of the gateway can come back after a stop.
pub fn set_status(db: &Db, turn: i64, status: &str) -> Result<()> {
    db.conn().execute("UPDATE turns SET status = ? WHERE id = ? AND answered = 0", params![status, turn])?;
    Ok(())
}

/// Saves the text so far, so a crash does not lose it.
pub fn save_draft(db: &Db, turn: i64, answer: &str) -> Result<()> {
    db.conn().execute("UPDATE turns SET answer = ? WHERE id = ?", params![redact(answer), turn])?;
    Ok(())
}

pub fn finish(db: &Db, turn: i64, ending: &Ending) -> Result<()> {
    end(&db.conn(), turn, ending)
}

/// The same as `finish`, for a save with more parts.
pub fn end(conn: &Connection, turn: i64, ending: &Ending) -> Result<()> {
    conn.execute(
        "UPDATE turns SET answer = ?, choices = ?, answered = ?, status = ?, error = ?, harness = ?, model = ?,
         tokens_in = ?, tokens_out = ? WHERE id = ?",
        params![
            redact(ending.answer),
            serde_json::to_string(ending.choices)?,
            now(),
            ending.status,
            redact(ending.error),
            ending.harness,
            ending.model,
            ending.tokens.map(|t| t.input),
            ending.tokens.map(|t| t.output),
            turn
        ],
    )?;
    Ok(())
}

/// Saves the start of a tool call. An agent can send the same call again with more detail, but the text of the person stays.
pub fn start_call(db: &Db, turn: i64, id: &str, name: &str, input: &str) -> Result<()> {
    db.conn().execute(
        "INSERT INTO calls (turn, id, name, input, status) VALUES (?, ?, ?, ?, 'running')
         ON CONFLICT (turn, id) DO UPDATE SET name = excluded.name, input = CASE WHEN is_changed THEN input ELSE excluded.input END",
        params![turn, id, name, redact(input)],
    )?;
    Ok(())
}

/// Saves the input that the person changed, in the place of the `old` one of the agent. A bot can call the same tool more
/// than once at a time, so the input says which call it is.
pub fn change_call(db: &Db, turn: i64, name: &str, old: &Value, new: &Value) -> Result<()> {
    // Each agent reports the input as text or as JSON.
    let (text, data) = (redact(&harness::detail(old)), serde_json::from_str::<Value>(&redact(&old.to_string())).ok());
    let same = |input: &str| input == text || (data.is_some() && serde_json::from_str(input).ok() == data);
    let conn = db.conn();
    let mut query = conn.prepare("SELECT id, input FROM calls WHERE turn = ? AND name = ? AND status = 'running' AND NOT is_changed ORDER BY rowid")?;
    let calls: Vec<(String, String)> =
        query.query_map(params![turn, name], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    if let Some((id, _)) = calls.iter().find(|(_, input)| same(input)) {
        conn.execute("UPDATE calls SET input = ?, is_changed = 1 WHERE turn = ? AND id = ?", params![redact(&new.to_string()), turn, id])?;
    }
    Ok(())
}

pub fn call_input(db: &Db, turn: i64, id: &str) -> Result<String> {
    Ok(db.conn().query_row("SELECT input FROM calls WHERE turn = ? AND id = ?", params![turn, id], |row| row.get(0))?)
}

pub fn set_call_who(db: &Db, turn: i64, id: &str, who: &str) -> Result<()> {
    db.conn().execute("UPDATE calls SET who = ? WHERE turn = ? AND id = ?", params![who, turn, id])?;
    Ok(())
}

pub fn end_call(db: &Db, turn: i64, id: &str, output: &str, status: &str) -> Result<()> {
    db.conn().execute(
        "UPDATE calls SET output = ?, status = ? WHERE turn = ? AND id = ?",
        params![cut(&redact(output), OUTPUT_LIMIT), status, turn, id],
    )?;
    Ok(())
}

pub fn turn(db: &Db, id: i64) -> Result<(String, Exchange)> {
    let conn = db.conn();
    let (chat, mut found) = conn
        .query_row(&format!("SELECT {COLUMNS}, chat FROM turns WHERE id = ?"), [id], |row| {
            Ok((row.get(14)?, exchange(row)?))
        })
        .optional()?
        .ok_or("This message is not in the history")?;
    found.calls = calls(&conn, id)?;
    (found.attached, found.made) = files::of_turn(&conn, id)?;
    Ok((chat, found))
}

/// Up to `PAGE_SIZE` turns of a chat before the turn `before`, oldest first. None starts at the end.
pub fn page(db: &Db, chat: &str, before: Option<i64>) -> Result<Vec<Exchange>> {
    let conn = db.conn();
    let mut query = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM turns WHERE chat = ? AND id < ? AND status != 'quiet' ORDER BY id DESC LIMIT {PAGE_SIZE}"
    ))?;
    let mut turns = query
        .query_map(params![chat, before.unwrap_or(i64::MAX)], exchange)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    turns.reverse();
    with_calls(&conn, turns)
}

/// The last turn of each chat, for the sidebar.
pub fn last_of_each(db: &Db) -> Result<HashMap<String, Vec<Exchange>>> {
    let conn = db.conn();
    let mut query = conn.prepare(&format!(
        "SELECT {COLUMNS}, chat FROM turns WHERE id IN (SELECT max(id) FROM turns WHERE status NOT IN {SILENT} GROUP BY chat)"
    ))?;
    let rows = query.query_map([], |row| Ok((row.get(14)?, vec![exchange(row)?])))?;
    let mut last: HashMap<String, Vec<Exchange>> = rows.collect::<rusqlite::Result<_>>()?;
    last.retain(|chat, _| side::main_of(chat).is_none());
    Ok(last)
}

/// The turns of a chat before `turn` that the session of `bot` does not know, with their calls, oldest first. `seen` is
/// the last turn of that session. Another bot of a group can answer an older turn after it.
pub fn between(db: &Db, chat: &str, bot: &str, seen: i64, turn: i64) -> Result<Vec<Exchange>> {
    let conn = db.conn();
    let mut query = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM turns WHERE chat = ?1 AND id < ?4 AND status NOT IN {SILENT} AND CASE WHEN bot = ?2 THEN id > ?3
         ELSE answered > 0 AND (id > ?3 OR answered >= (SELECT time FROM turns WHERE id = ?3)) END ORDER BY id"
    ))?;
    let turns = query.query_map(params![chat, bot, seen, turn], exchange)?.collect::<rusqlite::Result<_>>()?;
    with_calls(&conn, turns)
}

pub fn session(db: &Db, chat: &str, bot: &str, harness: &str) -> Result<Option<Session>> {
    Ok(db
        .conn()
        .query_row(
            "SELECT session, seen, profile FROM sessions WHERE chat = ? AND bot = ? AND harness = ?",
            [chat, bot, harness],
            |row| Ok(Session { id: row.get(0)?, seen: row.get(1)?, profile: row.get(2)? }),
        )
        .optional()?)
}

pub fn set_session(db: &Db, chat: &str, bot: &str, harness: &str, session: &Session) -> Result<()> {
    db.conn().execute(
        // A paused turn that goes on is older than the turn that went first, so `seen` never goes back.
        "INSERT INTO sessions (chat, bot, harness, session, seen, profile) VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT (chat, bot, harness) DO UPDATE SET profile = excluded.profile, session = excluded.session,
         seen = CASE WHEN session = excluded.session THEN max(seen, excluded.seen) ELSE excluded.seen END",
        params![chat, bot, harness, session.id, session.seen, session.profile],
    )?;
    Ok(())
}

pub fn forget_session(db: &Db, chat: &str, bot: &str, harness: &str) -> Result<()> {
    db.conn().execute("DELETE FROM sessions WHERE chat = ? AND bot = ? AND harness = ?", [chat, bot, harness])?;
    Ok(())
}

/// Forgets the agents' sessions of a bot, or of all bots, so what the person deleted leaves them too.
pub fn forget_sessions(db: &Db, bot: Option<&str>) -> Result<()> {
    db.conn().execute("DELETE FROM sessions WHERE ?1 IS NULL OR bot = ?1", [bot])?;
    Ok(())
}

/// Marks each turn that a crash or a quit cut off, and returns how many there were.
pub fn interrupt_open(db: &Db) -> Result<usize> {
    let conn = db.conn();
    conn.execute(
        &format!("UPDATE calls SET status = 'failed' WHERE status = 'running' AND turn IN (SELECT id FROM turns WHERE status IN {OPEN})"),
        [],
    )?;
    Ok(conn.execute(
        &format!("UPDATE turns SET status = 'interrupted', error = 'Crewdy closed during this turn', answered = ? WHERE status IN {OPEN}"),
        [now()],
    )?)
}

/// Deletes one chat with its side chats, and the agent sessions that know them.
pub fn remove(db: &Db, chat: &str) -> Result<()> {
    let sides = side::list(db, chat)?.into_iter().map(|side| side.id);
    for chat in std::iter::once(chat.to_string()).chain(sides) {
        let conn = db.conn();
        conn.execute("DELETE FROM turns WHERE chat = ?", [&chat])?;
        conn.execute("DELETE FROM sessions WHERE chat = ?", [&chat])?;
    }
    Ok(())
}

pub fn clear(db: &Db) -> Result<()> {
    db.conn().execute_batch("DELETE FROM turns; DELETE FROM sessions; VACUUM;")?;
    Ok(())
}

/// Deletes finished turns that are older than `days`. 0 keeps them all.
pub fn prune(db: &Db, days: u32) -> Result<()> {
    if days > 0 {
        let cutoff = now().saturating_sub(u64::from(days) * 24 * 60 * 60);
        db.conn().execute(&format!("DELETE FROM turns WHERE time < ? AND status NOT IN {OPEN}"), [cutoff])?;
    }
    Ok(())
}

fn line_around(text: &str, word: &str) -> Option<String> {
    // Lowercase can change the length of a letter, so the place counts in letters of the lowercase text.
    let lower = text.to_lowercase();
    let at = lower[..lower.find(&word.to_lowercase())?].chars().count();
    let from = at.saturating_sub(HIT_BEFORE);
    let line: String = text.chars().skip(from).take(HIT_LENGTH).collect();
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(if from > 0 { format!("…{line}") } else { line })
}

/// The newest turns of any chat that hold the text, in the prompt, the answer, or a tool call.
pub fn search(db: &Db, text: &str) -> Result<Vec<Hit>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let pattern = format!("%{}%", text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
    let conn = db.conn();
    let mut query = conn.prepare(&format!(
        "SELECT id, chat, bot, time, prompt, answer FROM turns
         WHERE status != 'quiet' AND (prompt LIKE ?1 ESCAPE '\\' OR answer LIKE ?1 ESCAPE '\\' OR id IN
         (SELECT turn FROM calls WHERE input LIKE ?1 ESCAPE '\\' OR output LIKE ?1 ESCAPE '\\'))
         ORDER BY id DESC LIMIT {HITS}"
    ))?;
    let rows = query.query_map([pattern], |row| {
        let (prompt, answer): (String, String) = (row.get(4)?, row.get(5)?);
        let line = line_around(&prompt, text)
            .or_else(|| line_around(&answer, text))
            .unwrap_or_else(|| "In a tool call".into());
        Ok(Hit { id: row.get(0)?, chat: row.get(1)?, bot: row.get(2)?, time: row.get(3)?, line })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The whole chat as Markdown, or none when it is empty. `name` gives the name of a bot by its ID.
pub fn transcript(db: &Db, chat: &str, name: impl Fn(&str) -> String) -> Result<Option<String>> {
    let mut parts = Vec::new();
    for turn in all(db, chat)? {
        if !turn.prompt.is_empty() {
            let author = sender(&turn.origin, "You", &name);
            parts.push(format!("**{author}:** {}", turn.prompt));
        }
        if !turn.attached.is_empty() {
            parts.push(format!("Attached: {}", files::names(&turn.attached)));
        }
        for call in &turn.calls {
            parts.push(format!("- {} ({}): `{}`", call.name, call.status, call.input.replace('`', "'").replace('\n', " ")));
        }
        if !turn.answer.is_empty() {
            parts.push(format!("**{}:** {}", name(&turn.bot), turn.answer));
        }
        if !turn.made.is_empty() {
            parts.push(format!("Files: {}", files::names(&turn.made)));
        }
        if !turn.error.is_empty() {
            parts.push(format!("*{}*", turn.error));
        }
    }
    Ok((!parts.is_empty()).then(|| parts.join("\n\n") + "\n"))
}

/// Every turn of a chat with something to read, oldest first.
pub fn all(db: &Db, chat: &str) -> Result<Vec<Exchange>> {
    let conn = db.conn();
    let mut query = conn.prepare(&format!("SELECT {COLUMNS} FROM turns WHERE chat = ? AND status NOT IN {SILENT} ORDER BY id"))?;
    let turns = query.query_map([chat], exchange)?.collect::<rusqlite::Result<_>>()?;
    with_calls(&conn, turns)
}

/// Moves the chats of an older Crewdy from history.json into the database, once. The file goes only after every
/// turn is saved.
pub fn import_json(db: &Db, path: &Path) -> Result<()> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let chats: HashMap<String, Vec<Exchange>> = serde_json::from_slice(&bytes)?;
    {
        let mut conn = db.conn();
        let all = conn.transaction()?;
        // The mark is part of the same save, so a crash before the file goes cannot bring the chats in twice.
        let done: i32 = all.query_row("PRAGMA application_id", [], |row| row.get(0))?;
        for (chat, turns) in chats.iter().filter(|_| done != IMPORTED) {
            for turn in turns {
                let status = if turn.answer.is_empty() { "failed" } else { "done" };
                all.execute(
                    "INSERT INTO turns (chat, bot, time, prompt, answer, choices, answered, origin, status)
                     VALUES (?1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        chat,
                        turn.time,
                        redact(&turn.prompt),
                        redact(&turn.answer),
                        serde_json::to_string(&turn.choices)?,
                        turn.answered,
                        if turn.prompt.is_empty() { "bot" } else { "user" },
                        status
                    ],
                )?;
            }
        }
        all.pragma_update(None, "application_id", IMPORTED)?;
        all.commit()?;
    }
    Ok(std::fs::remove_file(path)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn done(answer: &str) -> Ending<'_> {
        Ending { answer, status: "done", harness: "Codex", model: "m1", ..Ending::default() }
    }

    #[test]
    fn a_turn_keeps_its_calls_model_and_tokens() {
        let db = Db::in_memory();
        let id = add(&db, "b1", "b1", "user", "hi", "queued").unwrap();
        start_call(&db, id, "c1", "Shell", "ls").unwrap();
        set_call_who(&db, id, "c1", "you").unwrap();
        end_call(&db, id, "c1", "a.txt", "done").unwrap();
        finish(&db, id, &Ending { tokens: Some(Tokens { input: 5, output: 2 }), choices: &["Yes".into()], ..done("hello") }).unwrap();
        let turn = &page(&db, "b1", None).unwrap()[0];
        assert_eq!((turn.answer.as_str(), turn.model.as_str(), turn.choices.len()), ("hello", "m1", 1));
        assert_eq!(turn.tokens, Some(Tokens { input: 5, output: 2 }));
        assert_eq!((turn.calls[0].output.as_str(), turn.calls[0].who.as_str()), ("a.txt", "you"));
        assert_eq!(last_of_each(&db).unwrap()["b1"][0].id, id);
    }

    #[test]
    fn the_words_of_the_person_stay_on_their_own_call() {
        let db = Db::in_memory();
        let id = add(&db, "b1", "b1", "user", "mail them", "working").unwrap();
        let (sam, kim) = (json!({"to": "sam@x.example", "body": "Hi"}), json!({"to": "kim@x.example", "body": "Hi"}));
        let bye = json!({"to": "sam@x.example", "body": "Bye"});
        let (first, second) = (serde_json::to_string_pretty(&sam).unwrap(), kim.to_string());
        start_call(&db, id, "c1", "mail__send", &first).unwrap();
        start_call(&db, id, "c2", "mail__send", &second).unwrap();
        start_call(&db, id, "c3", "mail__draft", &first).unwrap();
        change_call(&db, id, "mail__send", &sam, &bye).unwrap();
        let inputs = || ["c1", "c2", "c3"].map(|call| call_input(&db, id, call).unwrap());
        assert_eq!(inputs(), [bye.to_string(), second.clone(), first.clone()]);
        // Codex sends each call again when it is complete.
        start_call(&db, id, "c1", "mail__send", &first).unwrap();
        start_call(&db, id, "c2", "mail__send", &second).unwrap();
        assert_eq!(inputs(), [bye.to_string(), second, first]);
        // A tool with one main field shows as text and not as JSON.
        let post = json!({"url": "https://x.example", "text": "Hi"});
        start_call(&db, id, "c4", "blog__post", &harness::detail(&post)).unwrap();
        change_call(&db, id, "blog__post", &post, &bye).unwrap();
        assert_eq!(call_input(&db, id, "c4").unwrap(), bye.to_string());
        let other = add(&db, "b1", "b1", "user", "again", "working").unwrap();
        start_call(&db, other, "c1", "mail__send", &kim.to_string()).unwrap();
        change_call(&db, other, "mail__send", &sam, &bye).unwrap();
        assert_eq!(call_input(&db, other, "c1").unwrap(), kim.to_string());
    }

    #[test]
    fn a_search_line_reads_letters_that_change_their_length() {
        // The lowercase of İ is one letter longer, and ẞ gets shorter.
        assert_eq!(line_around("İİ ẞ é find me", "FIND").unwrap(), "İİ ẞ é find me");
        assert_eq!(line_around(&"ẞ".repeat(300), "ß").unwrap().chars().count(), HIT_LENGTH);
        assert_eq!(line_around("abc", "x"), None);
    }

    #[test]
    fn a_secret_is_not_in_the_history() {
        let db = Db::in_memory();
        let key = format!("ghp_{}", "a1B2".repeat(9));
        let id = add(&db, "b1", "b1", "user", &format!("use {key}"), "queued").unwrap();
        start_call(&db, id, "c1", "Shell", &format!("echo {key}")).unwrap();
        end_call(&db, id, "c1", &key, "done").unwrap();
        finish(&db, id, &done(&format!("I used {key}"))).unwrap();
        assert!(search(&db, &key).unwrap().is_empty());
        assert!(!transcript(&db, "b1", str::to_string).unwrap().unwrap().contains(&key));
    }

    #[test]
    fn a_long_chat_opens_fast_and_in_pages() {
        let db = Db::in_memory();
        {
            let mut conn = db.conn();
            let all = conn.transaction().unwrap();
            for n in 0..5_000 {
                all.execute(
                    "INSERT INTO turns (chat, bot, time, prompt, answer, origin, status) VALUES ('b1', 'b1', 1, ?, 'ok', 'user', 'done')",
                    [format!("message {n}")],
                )
                .unwrap();
            }
            all.commit().unwrap();
        }
        let start = std::time::Instant::now();
        let last = page(&db, "b1", None).unwrap();
        let older = page(&db, "b1", Some(last[0].id)).unwrap();
        let hits = search(&db, "message 42").unwrap();
        assert!(start.elapsed().as_millis() < 1_000);
        assert_eq!((last.len(), last[99].prompt.as_str(), older[99].prompt.as_str()), (100, "message 4999", "message 4899"));
        assert_eq!(hits.len(), HITS);
        assert!(search(&db, "100%").unwrap().is_empty());
    }

    #[test]
    fn a_search_hit_shows_the_words_around_it() {
        let text = format!("{} İstanbul trip", "word ".repeat(30));
        assert!(line_around(&text, "trip").unwrap().contains("trip"));
        assert_eq!(line_around("short trip", "TRIP").unwrap(), "short trip");
        assert_eq!(line_around("none", "trip"), None);
    }

    #[test]
    fn a_restart_interrupts_open_turns() {
        let db = Db::in_memory();
        let id = add(&db, "b1", "b1", "user", "hi", "working").unwrap();
        start_call(&db, id, "c1", "Shell", "ls").unwrap();
        assert_eq!(interrupt_open(&db).unwrap(), 1);
        let (chat, found) = turn(&db, id).unwrap();
        assert_eq!((chat.as_str(), found.status.as_str(), found.calls[0].status.as_str()), ("b1", "interrupted", "failed"));
    }

    #[test]
    fn the_old_file_moves_in_once() {
        let dir = std::env::temp_dir().join(format!("crewdy-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("history.json");
        std::fs::write(&path, r#"{"b1":[{"time":1,"prompt":"hi","answer":"yo"},{"time":2,"prompt":"lost","answer":""}]}"#).unwrap();
        let db = Db::in_memory();
        let old = std::fs::read(&path).unwrap();
        import_json(&db, &path).unwrap();
        import_json(&db, &path).unwrap();
        // The program ended before the file went.
        std::fs::write(&path, old).unwrap();
        import_json(&db, &path).unwrap();
        let turns = page(&db, "b1", None).unwrap();
        assert_eq!((turns.len(), turns[0].answer.as_str(), turns[1].status.as_str()), (2, "yo", "failed"));
        assert!(!path.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
