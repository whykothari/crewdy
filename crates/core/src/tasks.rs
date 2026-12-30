//! The task list: what each bot works on, and what waits for the person. Bots add and update tasks with tools. An
//! approval is not a row here. The window shows the approvals that wait as tasks that need input.

use crate::Result;
use crate::db::Db;
use crate::redact::redact;
use crate::state::now;
use crewdy_protocol::Task;
use rusqlite::{OptionalExtension, Row, params};

const TITLE_LIMIT: usize = 120;
const MESSAGE_LIMIT: usize = 500;
/// The states that a bot can set. Only the person resolves a task.
const STATES: [&str; 4] = ["working", "needs_input", "review", "failed"];
const LIST: usize = 200;
const COLUMNS: &str = "id, bot, chat, title, state, message, created, updated, turn,
    state = 'failed' AND turn IN (SELECT id FROM turns WHERE status IN ('failed', 'interrupted'))";

fn task(row: &Row) -> rusqlite::Result<Task> {
    Ok(Task {
        id: row.get(0)?,
        bot: row.get(1)?,
        chat: row.get(2)?,
        title: row.get(3)?,
        state: row.get(4)?,
        message: row.get(5)?,
        created: row.get(6)?,
        updated: row.get(7)?,
        turn: row.get(8)?,
        can_retry: row.get(9)?,
    })
}

fn clean(text: &str, limit: usize) -> String {
    redact(&text.split_whitespace().collect::<Vec<_>>().join(" ")).chars().take(limit).collect()
}

pub fn add(db: &Db, bot: &str, chat: &str, turn: i64, title: &str) -> Result<i64> {
    let title = clean(title, TITLE_LIMIT);
    if title.is_empty() {
        return Err("Name the task".into());
    }
    let conn = db.conn();
    conn.execute(
        "INSERT INTO tasks (bot, chat, turn, title, state, message, created, updated) VALUES (?, ?, ?, ?, 'working', '', ?, ?)",
        params![bot, chat, turn, title, now(), now()],
    )?;
    Ok(conn.last_insert_rowid())
}

/// A bot's update of its own task.
pub fn update(db: &Db, bot: &str, turn: i64, id: i64, state: &str, message: &str) -> Result<Task> {
    if !STATES.contains(&state) {
        return Err("Use working, needs_input, review, or failed".into());
    }
    let changed = db.conn().execute(
        "UPDATE tasks SET state = ?, message = ?, turn = ?, updated = ? WHERE id = ? AND bot = ? AND state != 'resolved'",
        params![state, clean(message, MESSAGE_LIMIT), turn, now(), id, bot],
    )?;
    if changed == 0 {
        return Err("You have no such open task".into());
    }
    get(db, id)
}

pub fn get(db: &Db, id: i64) -> Result<Task> {
    let found = db.conn().query_row(&format!("SELECT {COLUMNS} FROM tasks WHERE id = ?"), [id], task).optional()?;
    Ok(found.ok_or("Crewdy has no such task")?)
}

/// Open tasks first, and the newest change first in each part.
pub fn list(db: &Db) -> Result<Vec<Task>> {
    let conn = db.conn();
    let mut query = conn.prepare(&format!("SELECT {COLUMNS} FROM tasks ORDER BY state = 'resolved', updated DESC, id DESC LIMIT ?"))?;
    Ok(query.query_map([LIST], task)?.collect::<rusqlite::Result<_>>()?)
}

/// The open tasks, of one bot or of all.
pub fn open(db: &Db, bot: Option<&str>) -> Result<Vec<Task>> {
    Ok(list(db)?.into_iter().filter(|task| task.state != "resolved" && bot.is_none_or(|bot| task.bot == bot)).collect())
}

/// The bot and the chat of each task that waits for the person: an answer, or another try.
pub fn needs(db: &Db) -> Result<Vec<(String, String)>> {
    let conn = db.conn();
    let mut query = conn.prepare("SELECT bot, chat FROM tasks WHERE state IN ('needs_input', 'failed')")?;
    Ok(query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
}

/// The person wrote to the bot, so its questions there have an answer, and `turn` goes on with them.
pub fn answered(db: &Db, bot: &str, chat: &str, turn: i64) -> Result<()> {
    db.conn().execute(
        "UPDATE tasks SET state = 'working', turn = ?, updated = ? WHERE bot = ? AND chat = ? AND state = 'needs_input'",
        params![turn, now(), bot, chat],
    )?;
    Ok(())
}

/// The turn `new` tries the work of the turn `old` again.
pub fn move_turn(db: &Db, old: i64, new: i64) -> Result<()> {
    db.conn().execute(
        "UPDATE tasks SET state = 'working', turn = ?, updated = ? WHERE turn = ? AND state = 'failed'",
        params![new, now(), old],
    )?;
    Ok(())
}

pub fn resolve(db: &Db, id: i64, resolved: bool) -> Result<()> {
    let state = if resolved { "resolved" } else { "review" };
    db.conn().execute("UPDATE tasks SET state = ?, updated = ? WHERE id = ?", params![state, now(), id])?;
    Ok(())
}

/// No bot works on a task after its turn ends. So it is ready for review, or it failed when `error` says why.
pub fn end_turn(db: &Db, turn: i64, error: &str) -> Result<()> {
    let (state, error) = (if error.is_empty() { "review" } else { "failed" }, clean(error, MESSAGE_LIMIT));
    db.conn().execute(
        "UPDATE tasks SET state = ?1, message = CASE WHEN ?2 = '' THEN message ELSE ?2 END, updated = ?3
         WHERE turn = ?4 AND state = 'working'",
        params![state, error, now(), turn],
    )?;
    Ok(())
}

/// A quit or a crash cut the work off.
pub fn fail_open(db: &Db) -> Result<()> {
    db.conn().execute("UPDATE tasks SET state = 'failed', message = 'Crewdy closed during this task' WHERE state = 'working'", [])?;
    Ok(())
}

pub fn delete_of(db: &Db, bot: &str) -> Result<()> {
    db.conn().execute("DELETE FROM tasks WHERE bot = ?", [bot])?;
    Ok(())
}

/// The chat goes, so its tasks have nothing to open.
pub fn delete_in(db: &Db, chat: &str) -> Result<()> {
    db.conn().execute("DELETE FROM tasks WHERE chat = ?", [chat])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bot_moves_only_its_own_open_tasks() {
        let db = Db::in_memory();
        let id = add(&db, "b1", "b1", 1, " Book  flights ").unwrap();
        assert_eq!(get(&db, id).unwrap().title, "Book flights");
        assert!(update(&db, "b2", 1, id, "review", "").is_err());
        assert!(update(&db, "b1", 1, id, "resolved", "").is_err());
        update(&db, "b1", 2, id, "needs_input", "Which day?").unwrap();
        assert_eq!(needs(&db).unwrap(), [("b1".to_string(), "b1".to_string())]);
        answered(&db, "b1", "b1", 3).unwrap();
        assert_eq!((get(&db, id).unwrap().state.as_str(), needs(&db).unwrap().len()), ("working", 0));
        resolve(&db, id, true).unwrap();
        assert!(update(&db, "b1", 2, id, "working", "").is_err());
        assert!(open(&db, None).unwrap().is_empty());
    }

    #[test]
    fn a_turn_that_ends_leaves_no_working_task() {
        let db = Db::in_memory();
        let (one, two) = (add(&db, "b1", "b1", 1, "One").unwrap(), add(&db, "b1", "b1", 1, "Two").unwrap());
        update(&db, "b1", 1, two, "review", "Done").unwrap();
        end_turn(&db, 1, "No network").unwrap();
        assert_eq!((get(&db, one).unwrap().state.as_str(), get(&db, two).unwrap().state.as_str()), ("failed", "review"));
        move_turn(&db, 1, 5).unwrap();
        end_turn(&db, 5, "").unwrap();
        assert_eq!((get(&db, one).unwrap().state.as_str(), get(&db, two).unwrap().message.as_str()), ("review", "Done"));
    }
}
