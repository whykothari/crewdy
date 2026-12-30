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
const COLUMNS: &str = "id, bot, chat, title, state, message, created, updated";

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

/// The tasks that wait for the person's answer.
pub fn needs(db: &Db) -> Result<Vec<Task>> {
    Ok(list(db)?.into_iter().filter(|task| task.state == "needs_input").collect())
}

pub fn resolve(db: &Db, id: i64, resolved: bool) -> Result<()> {
    let state = if resolved { "resolved" } else { "review" };
    db.conn().execute("UPDATE tasks SET state = ?, updated = ? WHERE id = ?", params![state, now(), id])?;
    Ok(())
}

/// A turn that stopped cannot go on with its tasks.
pub fn fail_turn(db: &Db, turn: i64, why: &str) -> Result<()> {
    db.conn().execute(
        "UPDATE tasks SET state = 'failed', message = ?, updated = ? WHERE turn = ? AND state = 'working'",
        params![clean(why, MESSAGE_LIMIT), now(), turn],
    )?;
    Ok(())
}

pub fn delete_of(db: &Db, bot: &str) -> Result<()> {
    db.conn().execute("DELETE FROM tasks WHERE bot = ?", [bot])?;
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
        assert_eq!(needs(&db).unwrap()[0].message, "Which day?");
        resolve(&db, id, true).unwrap();
        assert!(update(&db, "b1", 2, id, "working", "").is_err());
        assert!(needs(&db).unwrap().is_empty());
    }

    #[test]
    fn a_turn_that_stops_fails_its_working_tasks() {
        let db = Db::in_memory();
        let (one, two) = (add(&db, "b1", "b1", 1, "One").unwrap(), add(&db, "b1", "b1", 1, "Two").unwrap());
        update(&db, "b1", 1, two, "review", "Done").unwrap();
        fail_turn(&db, 1, "No network").unwrap();
        assert_eq!((get(&db, one).unwrap().state.as_str(), get(&db, two).unwrap().state.as_str()), ("failed", "review"));
    }
}
