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
", "
    -- `bot` is null for a memory of all bots. `off_for` is a JSON list of bot IDs.
    CREATE TABLE memories (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        text TEXT NOT NULL,
        bot TEXT,
        author TEXT NOT NULL,
        source TEXT NOT NULL,
        evidence TEXT NOT NULL,
        time INTEGER NOT NULL,
        confirmed INTEGER NOT NULL,
        off_for TEXT NOT NULL DEFAULT '[]',
        -- The turn where a bot proposed it, or 0.
        turn INTEGER NOT NULL DEFAULT 0
    );
    -- The last turn of each bot that Crewdy looked at for new memories.
    CREATE TABLE learned (bot TEXT PRIMARY KEY, turn INTEGER NOT NULL);
    CREATE TABLE routines (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        bot TEXT NOT NULL,
        name TEXT NOT NULL,
        instruction TEXT NOT NULL,
        schedule TEXT NOT NULL,
        is_on INTEGER NOT NULL,
        next INTEGER NOT NULL,
        last INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE runs (
        turn INTEGER PRIMARY KEY REFERENCES turns (id) ON DELETE CASCADE,
        routine INTEGER NOT NULL REFERENCES routines (id) ON DELETE CASCADE,
        time INTEGER NOT NULL,
        note TEXT NOT NULL
    );
", "
    -- `bots` is a JSON list of bot IDs, and the first one leads.
    CREATE TABLE chats (
        id TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        name TEXT NOT NULL,
        icon TEXT NOT NULL,
        purpose TEXT NOT NULL,
        bots TEXT NOT NULL,
        archived INTEGER NOT NULL DEFAULT 0,
        unread INTEGER NOT NULL DEFAULT 0,
        created INTEGER NOT NULL
    );
    CREATE TABLE tasks (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        bot TEXT NOT NULL,
        chat TEXT NOT NULL,
        turn INTEGER NOT NULL,
        title TEXT NOT NULL,
        state TEXT NOT NULL,
        message TEXT NOT NULL,
        created INTEGER NOT NULL,
        updated INTEGER NOT NULL
    );
    CREATE TABLE pages (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        bot TEXT NOT NULL,
        title TEXT NOT NULL,
        kind TEXT NOT NULL,
        body TEXT NOT NULL,
        revision INTEGER NOT NULL,
        updated INTEGER NOT NULL,
        chat TEXT NOT NULL
    );
    CREATE TABLE page_revisions (
        page INTEGER NOT NULL REFERENCES pages (id) ON DELETE CASCADE,
        revision INTEGER NOT NULL,
        title TEXT NOT NULL,
        body TEXT NOT NULL,
        time INTEGER NOT NULL,
        PRIMARY KEY (page, revision)
    );
    -- `file` is the text that the person turned on. Another text in the file is off until the person sees it.
    CREATE TABLE skills (name TEXT PRIMARY KEY, is_on INTEGER NOT NULL, bots TEXT NOT NULL, file TEXT NOT NULL);
    -- `seen` is the text of a tracker's page at its last check, and `fails` counts the checks that failed in a row.
    ALTER TABLE routines ADD COLUMN kind TEXT NOT NULL DEFAULT 'routine';
    ALTER TABLE routines ADD COLUMN url TEXT NOT NULL DEFAULT '';
    ALTER TABLE routines ADD COLUMN level TEXT NOT NULL DEFAULT 'notice';
    ALTER TABLE routines ADD COLUMN seen TEXT NOT NULL DEFAULT '';
    ALTER TABLE routines ADD COLUMN fails INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE routines ADD COLUMN problem TEXT NOT NULL DEFAULT '';
", "
    -- `server` is the JSON of `apps::Server`, with no secret in it. `origin` is empty, `source`, or the key of an item
    -- in the person's own setup. `approved` is the fingerprint of the command and the code that the person approved.
    CREATE TABLE apps (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        description TEXT NOT NULL,
        icon TEXT NOT NULL,
        source TEXT NOT NULL,
        origin TEXT NOT NULL,
        server TEXT NOT NULL,
        approved TEXT NOT NULL DEFAULT '',
        state TEXT NOT NULL,
        problem TEXT NOT NULL DEFAULT '',
        bots TEXT NOT NULL DEFAULT '[]',
        saved TEXT NOT NULL DEFAULT '[]'
    );
    CREATE TABLE app_tools (
        app TEXT NOT NULL REFERENCES apps (id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        description TEXT NOT NULL,
        schema TEXT NOT NULL,
        class TEXT NOT NULL,
        says_read INTEGER NOT NULL,
        off_for TEXT NOT NULL DEFAULT '[]',
        PRIMARY KEY (app, name)
    );
    CREATE TABLE app_sources (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        place TEXT NOT NULL UNIQUE,
        commit_id TEXT NOT NULL DEFAULT '',
        problem TEXT NOT NULL DEFAULT ''
    );
    -- `token` is a hash, so the file cannot give access.
    CREATE TABLE outside_agents (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        name TEXT NOT NULL UNIQUE,
        token TEXT NOT NULL,
        level TEXT NOT NULL,
        bots TEXT NOT NULL,
        is_on INTEGER NOT NULL DEFAULT 1,
        created INTEGER NOT NULL,
        used INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE setup (key TEXT PRIMARY KEY, bots TEXT NOT NULL);
", "
    ALTER TABLE routines ADD COLUMN steps TEXT NOT NULL DEFAULT '';
", "
    -- The Telegram bot that brings the messages of the person, in one row at most. Its key is a secret, so it is not here.
    CREATE TABLE phone (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        name TEXT NOT NULL,
        person INTEGER NOT NULL DEFAULT 0,
        person_name TEXT NOT NULL DEFAULT '',
        seen INTEGER NOT NULL DEFAULT 0,
        bot TEXT NOT NULL DEFAULT '',
        notices INTEGER NOT NULL DEFAULT 0
    );
", "
    -- The files of a turn. `made` is 0 for a file that the person attached, and 1 for one that the bot made or changed.
    -- `path` starts in the work folder of the bot.
    CREATE TABLE files (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        turn INTEGER NOT NULL REFERENCES turns (id) ON DELETE CASCADE,
        made INTEGER NOT NULL,
        path TEXT NOT NULL,
        name TEXT NOT NULL,
        kind TEXT NOT NULL,
        size INTEGER NOT NULL,
        time INTEGER NOT NULL,
        UNIQUE (turn, made, path)
    );
", "
    -- An idea that the person turned down stays, so the bot does not bring it again.
    CREATE TABLE ideas (
        id INTEGER PRIMARY KEY, bot TEXT NOT NULL, title TEXT NOT NULL, why TEXT NOT NULL, prompt TEXT NOT NULL,
        state TEXT NOT NULL, created INTEGER NOT NULL
    );
    CREATE TABLE idea_bots (bot TEXT PRIMARY KEY, is_on INTEGER NOT NULL, asked TEXT NOT NULL DEFAULT '');
    CREATE TABLE comments (
        id INTEGER PRIMARY KEY, page INTEGER NOT NULL REFERENCES pages (id) ON DELETE CASCADE, quote TEXT NOT NULL,
        place INTEGER NOT NULL, text TEXT NOT NULL, turn INTEGER NOT NULL, created INTEGER NOT NULL
    );
    CREATE INDEX comments_page ON comments (page);
    -- The bots that a bot made. A row stays when its bot goes, so the limit for a day holds.
    CREATE TABLE made_bots (bot TEXT NOT NULL, author TEXT NOT NULL, created INTEGER NOT NULL);
", "
    -- `at` is the local date and time of work that runs once, or empty. `quiet` hides a run with nothing to report: 0 is
    -- off, 1 is on, and 2 is a routine from before this switch, which goes on as before. `made_in` is the turn in which a
    -- bot made a reminder.
    ALTER TABLE routines ADD COLUMN at TEXT NOT NULL DEFAULT '';
    ALTER TABLE routines ADD COLUMN quiet INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE routines ADD COLUMN made_in INTEGER NOT NULL DEFAULT 0;
    UPDATE routines SET quiet = 2;
    -- The person changed the input, so the one of the agent never comes back.
    ALTER TABLE calls ADD COLUMN is_changed INTEGER NOT NULL DEFAULT 0;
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

    #[test]
    fn an_old_routine_keeps_its_rule_for_a_quiet_run() {
        let conn = Connection::open_in_memory().unwrap();
        let step = STEPS.iter().position(|sql| sql.contains("ADD COLUMN quiet")).unwrap();
        STEPS[..step].iter().for_each(|sql| conn.execute_batch(sql).unwrap());
        conn.pragma_update(None, "user_version", step).unwrap();
        let sql = "INSERT INTO routines (bot, name, instruction, schedule, is_on, next, last) VALUES ('b1', 'a', 'b', '0 8 * * *', 1, 1, 0)";
        conn.execute(sql, []).unwrap();
        let db = Db::ready(conn).unwrap();
        db.conn().execute(sql, []).unwrap();
        let quiet = |id: i64| db.conn().query_row("SELECT quiet FROM routines WHERE id = ?", [id], |row| row.get::<_, i64>(0)).unwrap();
        assert_eq!((quiet(1), quiet(2)), (2, 0));
    }
}
