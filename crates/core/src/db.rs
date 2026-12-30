//! crewdy.db: one SQLite file for everything that grows, such as the chats, the rules, and the activity log. The
//! bots stay in state.json. This module opens the file and makes the tables. Each other module holds its own queries.

use crate::Result;
use rusqlite::Connection;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Each step runs once, in order. `user_version` in the file counts the steps that ran, so never change an old one.
const STEPS: &[&str] = &["
    CREATE TABLE turns (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        chat TEXT NOT NULL,
        bot TEXT NOT NULL,
        time INTEGER NOT NULL,
        prompt TEXT NOT NULL,
        answer TEXT NOT NULL DEFAULT '',
        choices TEXT NOT NULL DEFAULT '[]',
        answered INTEGER NOT NULL DEFAULT 0,
        status TEXT NOT NULL,
        error TEXT NOT NULL DEFAULT '',
        origin TEXT NOT NULL,
        harness TEXT NOT NULL DEFAULT '',
        model TEXT NOT NULL DEFAULT '',
        tokens_in INTEGER,
        tokens_out INTEGER
    );
    CREATE INDEX turns_by_chat ON turns (chat, id);
    CREATE TABLE calls (
        turn INTEGER NOT NULL REFERENCES turns (id) ON DELETE CASCADE,
        id TEXT NOT NULL,
        name TEXT NOT NULL,
        input TEXT NOT NULL,
        output TEXT NOT NULL DEFAULT '',
        status TEXT NOT NULL,
        who TEXT NOT NULL DEFAULT '',
        PRIMARY KEY (turn, id)
    );
    -- The agent's own session of one bot in one chat. `seen` is the last turn that this session knows.
    CREATE TABLE sessions (
        chat TEXT NOT NULL,
        bot TEXT NOT NULL,
        harness TEXT NOT NULL,
        session TEXT NOT NULL,
        seen INTEGER NOT NULL,
        profile TEXT NOT NULL,
        PRIMARY KEY (chat, bot, harness)
    );
    CREATE TABLE rules (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        bot TEXT NOT NULL,
        tool TEXT NOT NULL,
        level TEXT NOT NULL,
        created INTEGER NOT NULL,
        UNIQUE (bot, tool)
    );
    CREATE TABLE audit (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        time INTEGER NOT NULL,
        bot TEXT NOT NULL,
        tool TEXT NOT NULL,
        kind TEXT NOT NULL,
        input TEXT NOT NULL,
        result TEXT NOT NULL,
        who TEXT NOT NULL
    );
    -- A row of the log never changes. Only its age removes it.
    CREATE TRIGGER audit_is_fixed BEFORE UPDATE ON audit BEGIN SELECT RAISE(ABORT, 'the log is append-only'); END;
"];

pub struct Db(Mutex<Connection>);

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let db = Self::ready(Connection::open(path)?)?;
        crate::only_mine(path)?;
        Ok(db)
    }

    fn ready(mut conn: Connection) -> Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;")?;
        let done: usize = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if done > STEPS.len() {
            return Err("A newer Crewdy made this chat file. Update Crewdy.".into());
        }
        for (step, sql) in STEPS.iter().enumerate().skip(done) {
            let step_done = conn.transaction()?;
            step_done.execute_batch(sql)?;
            step_done.pragma_update(None, "user_version", step + 1)?;
            step_done.commit()?;
        }
        Ok(Self(Mutex::new(conn)))
    }

    /// The connection. Hold it for one short job only, because every other query waits for it.
    pub fn conn(&self) -> MutexGuard<'_, Connection> {
        // A crash of one thread leaves the file whole, so the rest of the app goes on.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    pub fn in_memory() -> Self {
        Self::ready(Connection::open_in_memory().unwrap()).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_opens_twice_and_a_newer_one_is_refused() {
        let dir = std::env::temp_dir().join(format!("crewdy-db-{}", std::process::id()));
        let path = dir.join("crewdy.db");
        drop(Db::open(&path).unwrap());
        let db = Db::open(&path).unwrap();
        db.conn().pragma_update(None, "user_version", 999).unwrap();
        drop(db);
        assert!(Db::open(&path).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
