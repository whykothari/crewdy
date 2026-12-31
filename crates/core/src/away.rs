//! What changes while the person is away: the screen is locked, or they chose "I am away". With the stricter rules an
//! "always allow" rule does not count then, a question waits longer, and no bot starts new scheduled work. When the
//! person is back, one card says what waits and what finished.

use crate::api::Crewdy;
use crate::approvals::{self, Ask, Verdict};
use crate::db::Db;
use crate::sandbox::Walls;
use crate::state::now;
use crate::turns::FILES;
use crate::{Result, bot_dir, data_dir, settings, tasks};
use crewdy_protocol::{Back, Finished};
use rusqlite::params;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The system starts a program to tell whether the screen is locked, so Crewdy asks at most this often.
const LOCK_CHECK: Duration = Duration::from_secs(2);
const FINISHED: usize = 8;
const TITLE_LENGTH: usize = 80;

#[derive(Default)]
struct Now {
    /// The person chose "I am away".
    chosen: bool,
    since: Option<u64>,
    back: Option<Back>,
}

#[derive(Default)]
pub struct Away {
    now: Mutex<Now>,
    locked: Mutex<Option<(Instant, bool)>>,
}

impl Away {
    /// Takes in whether the person is away now. Returns when they left, when they just came back.
    fn moved(&self, away: bool, time: u64) -> Option<u64> {
        let mut now = self.now.lock().unwrap();
        if !away {
            return now.since.take();
        }
        if now.since.is_none() {
            // Who leaves again before they read the card finds all of it later.
            now.since = Some(now.back.take().map_or(time, |back| back.since));
        }
        None
    }
}

/// The first line that says what a turn was about.
fn title(prompt: &str, answer: &str) -> String {
    let own = prompt.lines().map(str::trim).filter(|line| !line.starts_with('>') && !line.starts_with("Comment on page"));
    let line = own.chain(answer.lines().map(str::trim)).find(|line| !line.is_empty()).unwrap_or_default();
    match line.char_indices().nth(TITLE_LENGTH) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.into(),
    }
}

/// The turns that ended since then. What one bot asked another one is part of the turn that asked.
fn finished(db: &Db, since: u64) -> Result<Vec<Finished>> {
    let conn = db.conn();
    let mut query = conn.prepare(
        "SELECT id, chat, bot, prompt, answer, status, (SELECT name FROM routines WHERE origin = 'routine:' || routines.id) FROM turns WHERE answered >= ? AND status IN ('done', 'failed')
         AND origin NOT LIKE 'bot:%' AND origin NOT LIKE 'outside:%' ORDER BY answered DESC, id DESC LIMIT ?",
    )?;
    let rows = query.query_map(params![since, FINISHED], |row| {
        let (prompt, answer, status, routine): (String, String, String, Option<String>) = (row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?);
        let title = routine.unwrap_or_else(|| title(&prompt, &answer));
        Ok(Finished { turn: row.get(0)?, chat: row.get(1)?, bot: row.get(2)?, title, failed: status == "failed" })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

impl Crewdy {
    fn is_locked(&self) -> bool {
        let mut known = self.away.locked.lock().unwrap();
        match *known {
            Some((checked, locked)) if checked.elapsed() < LOCK_CHECK => locked,
            _ => {
                let locked = self.host.screen_locked();
                *known = Some((Instant::now(), locked));
                locked
            }
        }
    }

    pub(crate) fn is_away(&self) -> bool {
        self.chose_away() || self.is_locked()
    }

    /// True when the person said that they are away.
    pub(crate) fn chose_away(&self) -> bool {
        self.away.now.lock().unwrap().chosen
    }

    /// True while the stricter rules hold.
    pub(crate) fn is_strict(&self) -> bool {
        settings::load().stricter_away && self.is_away()
    }

    /// Says what Crewdy does with an action of a bot. While the person is away, their "always allow" rules can ask.
    pub(crate) fn judge(&self, bot: &str, ask: &Ask, walls: &Walls) -> Result<Verdict> {
        let verdict = approvals::judge(&self.db, bot, ask, &data_dir(), &bot_dir(bot).join(FILES), walls)?;
        Ok(if verdict == Verdict::Allow && self.is_strict() { Verdict::Ask(None) } else { verdict })
    }

    /// Refuses new scheduled work while the stricter rules hold.
    pub(crate) fn starts_work(&self) -> Result<()> {
        if self.is_strict() {
            return Err("The person is away, so you cannot start new scheduled work now. Say in your reply what you want to schedule.".into());
        }
        Ok(())
    }

    pub(crate) fn set_away(&self, away: bool) -> Result<()> {
        self.away.now.lock().unwrap().chosen = away;
        self.watch_away()?;
        self.changed();
        Ok(())
    }

    /// The person sent something, so they are back.
    pub(crate) fn person_is_here(&self) {
        if self.chose_away()
            && let Err(error) = self.set_away(false)
        {
            eprintln!("away: {error}");
        }
    }

    pub(crate) fn back(&self) -> Option<Back> {
        self.away.now.lock().unwrap().back.clone()
    }

    pub(crate) fn close_back(&self) {
        self.away.now.lock().unwrap().back = None;
        self.changed();
    }

    /// Notices when the person leaves and when they are back. A locked screen counts only with the stricter rules, so
    /// nothing changes for a person who did not choose them.
    pub(crate) fn watch_away(&self) -> Result<()> {
        let strict = self.is_strict();
        if strict {
            self.approvals.wait_longer();
        }
        let Some(since) = self.away.moved(strict || self.chose_away(), now()) else {
            return Ok(());
        };
        let finished = finished(&self.db, since)?;
        let waits = !self.approvals.list().is_empty() || !self.logins.list().is_empty() || !tasks::needs(&self.db)?.is_empty();
        if waits || !finished.is_empty() {
            let mut now = self.away.now.lock().unwrap();
            match &mut now.since {
                // They left again while Crewdy made the list, so the next card starts at the same time.
                Some(left) => *left = since,
                None => now.back = Some(Back { since, finished }),
            }
        }
        self.changed();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history;

    #[test]
    fn the_person_leaves_once_and_comes_back_once() {
        let away = Away::default();
        assert_eq!((away.moved(false, 1), away.moved(true, 5), away.moved(true, 9)), (None, None, None));
        assert_eq!((away.moved(false, 12), away.moved(false, 13)), (Some(5), None));
        // They left again and did not close the card.
        away.now.lock().unwrap().back = Some(Back { since: 5, ..Back::default() });
        away.moved(true, 20);
        assert!(away.now.lock().unwrap().back.is_none());
        assert_eq!(away.moved(false, 30), Some(5));
    }

    #[test]
    fn the_card_names_only_what_the_person_waits_for() {
        let db = Db::in_memory();
        let end = |origin: &str, prompt: &str, status: &str| {
            let turn = history::add(&db, "b1", "b1", origin, prompt, "queued").unwrap();
            history::finish(&db, turn, &history::Ending { answer: "\nHello there", status, ..Default::default() }).unwrap();
        };
        end("user", "Comment on page 3:\n\n> old words\n\nBook it", "done");
        end("bot:b2", "Find flights", "done");
        end("routine:1", "", "failed");
        end("routine:1", "Nothing new", "quiet");
        let found = finished(&db, now() - 5).unwrap();
        assert_eq!(found.iter().map(|one| (one.title.as_str(), one.failed)).collect::<Vec<_>>(), [("Hello there", true), ("Book it", false)]);
        assert!(finished(&db, now() + 5).unwrap().is_empty());
        assert_eq!(title(&"é".repeat(90), "").chars().count(), TITLE_LENGTH + 1);
    }
}
