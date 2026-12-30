//! Work that a bot does on a schedule. Crewdy keeps the schedule, so it works the same for every agent. A run is a
//! background turn in the bot's own chat, so the person can ask about it later.

use crate::Result;
use crate::api::Crewdy;
use crate::db::Db;
use crate::schedule::Schedule;
use crate::state::now;
use crate::turns::Lane;
use crewdy_protocol::{Routine, Run};
use rusqlite::{OptionalExtension, Row, params};
use std::thread;
use std::time::Duration;

const TICK: Duration = Duration::from_secs(10);
/// A run that starts later than this gets a note that says so.
const LATE_SECONDS: u64 = 5 * 60;
const LATE: &str = "Late, because this computer was asleep or Crewdy was closed";
const RUNS: usize = 50;
const NAME_LIMIT: usize = 60;
const TEXT_LIMIT: usize = 5_000;
const COLUMNS: &str = "id, bot, name, instruction, schedule, is_on, next, last";
/// The start of a turn's origin when a routine sent it.
pub const ORIGIN: &str = "routine:";

fn routine(row: &Row) -> rusqlite::Result<Routine> {
    Ok(Routine {
        id: row.get(0)?,
        bot: row.get(1)?,
        name: row.get(2)?,
        instruction: row.get(3)?,
        schedule: row.get(4)?,
        on: row.get(5)?,
        next: row.get(6)?,
        last: row.get(7)?,
    })
}

/// Checks a routine, and gives the time of its next run.
pub fn check(db: &Db, wanted: &Routine) -> Result<u64> {
    let (name, instruction) = (wanted.name.trim(), wanted.instruction.trim());
    // The card for the person shows the name on a line of its own.
    if name.is_empty() || name.chars().count() > NAME_LIMIT || name.contains(char::is_control) {
        return Err(format!("Use 1 to {NAME_LIMIT} characters on one line for the name").into());
    }
    if instruction.is_empty() || instruction.chars().count() > TEXT_LIMIT {
        return Err(format!("Use 1 to {TEXT_LIMIT} characters for the instruction").into());
    }
    Schedule::parse(&wanted.schedule)?.next(db, now())
}

/// Saves a routine and works out its next run. An ID of 0 makes a new one. Returns the ID.
pub fn save(db: &Db, wanted: &Routine) -> Result<i64> {
    let next = check(db, wanted)?;
    let (name, instruction) = (wanted.name.trim(), wanted.instruction.trim());
    let conn = db.conn();
    if wanted.id == 0 {
        conn.execute(
            "INSERT INTO routines (bot, name, instruction, schedule, is_on, next, last) VALUES (?, ?, ?, ?, ?, ?, 0)",
            params![wanted.bot, name, instruction, wanted.schedule.trim(), wanted.on, next],
        )?;
        return Ok(conn.last_insert_rowid());
    }
    let changed = conn.execute(
        "UPDATE routines SET name = ?, instruction = ?, schedule = ?, is_on = ?, next = ? WHERE id = ? AND bot = ?",
        params![name, instruction, wanted.schedule.trim(), wanted.on, next, wanted.id, wanted.bot],
    )?;
    if changed == 0 { Err("This bot has no such routine".into()) } else { Ok(wanted.id) }
}

pub fn get(db: &Db, id: i64) -> Result<Routine> {
    let found = db.conn().query_row(&format!("SELECT {COLUMNS} FROM routines WHERE id = ?"), [id], routine).optional()?;
    Ok(found.ok_or("Crewdy has no such routine")?)
}

pub fn list(db: &Db, bot: Option<&str>) -> Result<Vec<Routine>> {
    let conn = db.conn();
    let mut query = conn.prepare(&format!("SELECT {COLUMNS} FROM routines WHERE ?1 IS NULL OR bot = ?1 ORDER BY id"))?;
    Ok(query.query_map([bot], routine)?.collect::<rusqlite::Result<_>>()?)
}

pub fn delete(db: &Db, id: i64) -> Result<()> {
    db.conn().execute("DELETE FROM routines WHERE id = ?", [id])?;
    Ok(())
}

pub fn delete_of(db: &Db, bot: &str) -> Result<()> {
    db.conn().execute("DELETE FROM routines WHERE bot = ?", [bot])?;
    Ok(())
}

/// The newest runs of a routine, with how each one ended.
pub fn runs(db: &Db, id: i64) -> Result<Vec<Run>> {
    let conn = db.conn();
    let mut query = conn.prepare(
        "SELECT runs.turn, runs.routine, runs.time, runs.note, turns.status, turns.answer, turns.error
         FROM runs JOIN turns ON turns.id = runs.turn WHERE runs.routine = ? ORDER BY runs.turn DESC LIMIT ?",
    )?;
    let rows = query.query_map(params![id, RUNS], |row| {
        Ok(Run {
            turn: row.get(0)?,
            routine: row.get(1)?,
            time: row.get(2)?,
            note: row.get(3)?,
            status: row.get(4)?,
            result: row.get(5)?,
            error: row.get(6)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Remembers that a turn is a run of a routine.
pub fn add_run(db: &Db, id: i64, turn: i64, note: &str) -> Result<()> {
    db.conn().execute("INSERT INTO runs (turn, routine, time, note) VALUES (?, ?, ?, ?)", params![turn, id, now(), note])?;
    Ok(())
}

/// True while the last run of a routine is not at its end.
fn is_running(db: &Db, id: i64) -> Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM runs JOIN turns ON turns.id = runs.turn WHERE routine = ? AND answered = 0)";
    Ok(db.conn().query_row(sql, [id], |row| row.get(0))?)
}

/// The routines that must run now. Each one gets its next time first, so it runs once also after a long sleep. A run
/// that takes longer than the schedule does not pile up.
fn take_due(db: &Db, time: u64) -> Result<Vec<(Routine, bool)>> {
    let mut due: Vec<Routine> = list(db, None)?;
    due.retain(|routine| routine.on && routine.next <= time);
    let mut ready = Vec::new();
    for routine in due {
        let next = Schedule::parse(&routine.schedule)?.next(db, time)?;
        db.conn().execute("UPDATE routines SET next = ? WHERE id = ?", params![next, routine.id])?;
        if !is_running(db, routine.id)? {
            db.conn().execute("UPDATE routines SET last = ? WHERE id = ?", params![time, routine.id])?;
            ready.push(routine);
        }
    }
    Ok(ready.into_iter().map(|routine| { let late = routine.next + LATE_SECONDS < time; (routine, late) }).collect())
}

impl Crewdy {
    pub(crate) fn run_routine(&'static self, routine: &Routine, note: &str) -> Result<()> {
        let turn = self.queue_prompt(&routine.bot, &routine.bot, &routine.instruction, Lane::Background, &format!("{ORIGIN}{}", routine.id))?;
        add_run(&self.db, routine.id, turn, note)
    }

    /// Starts the routines at their times, until the program ends.
    pub(crate) fn keep_schedule(&'static self) {
        loop {
            match take_due(&self.db, now()) {
                Ok(due) => {
                    for (routine, late) in due {
                        if let Err(error) = self.run_routine(&routine, if late { LATE } else { "" }) {
                            eprintln!("routine {}: {error}", routine.id);
                        }
                    }
                }
                Err(error) => eprintln!("routines: {error}"),
            }
            thread::sleep(TICK);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history;

    fn daily(bot: &str) -> Routine {
        Routine { bot: bot.into(), name: "Morning".into(), instruction: "Check the news".into(), schedule: "0 8 * * *".into(), on: true, ..Routine::default() }
    }

    #[test]
    fn a_missed_routine_runs_once_and_late() {
        let db = Db::in_memory();
        let id = save(&db, &daily("b1")).unwrap();
        let first = get(&db, id).unwrap().next;
        assert!(take_due(&db, first - 1).unwrap().is_empty());
        let due = take_due(&db, first + 3 * 24 * 60 * 60 + 600).unwrap();
        assert_eq!((due.len(), due[0].1), (1, true));
        assert!(take_due(&db, first + 3 * 24 * 60 * 60 + 601).unwrap().is_empty());
        let next = get(&db, id).unwrap().next;
        assert!(!take_due(&db, next).unwrap()[0].1);
        // The last run still works, so the next one is left out.
        let turn = history::add(&db, "b1", "b1", "routine:1", "x", "working").unwrap();
        add_run(&db, id, turn, "").unwrap();
        let next = get(&db, id).unwrap().next;
        assert!(take_due(&db, next).unwrap().is_empty() && get(&db, id).unwrap().next > next);
    }

    #[test]
    fn a_paused_routine_stays_quiet_and_a_bad_one_is_refused() {
        let db = Db::in_memory();
        let id = save(&db, &daily("b1")).unwrap();
        save(&db, &Routine { id, on: false, ..daily("b1") }).unwrap();
        assert!(take_due(&db, now() + 7 * 24 * 60 * 60).unwrap().is_empty());
        assert!(save(&db, &Routine { id, ..daily("b2") }).is_err());
        assert!(save(&db, &Routine { schedule: "soon".into(), ..daily("b1") }).is_err());
        assert!(save(&db, &Routine { name: " ".into(), ..daily("b1") }).is_err());
        delete_of(&db, "b1").unwrap();
        assert!(list(&db, None).unwrap().is_empty());
    }
}
