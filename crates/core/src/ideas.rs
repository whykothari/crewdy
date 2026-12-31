//! Work that a bot suggests. When the person turned it on, Crewdy asks the bot once a day in a round that no chat shows.
//! In a round the bot can only read and call `suggest_work`. An idea starts only when the person says so.

use crate::api::{Crewdy, PROMPT};
use crate::approvals::{self, Ask, SHELL, Verdict};
use crate::db::Db;
use crate::harness::{self, Decision, Listen, Stop, Turn, Update};
use crate::memory::{self, plain};
use crate::platform::Sound;
use crate::redact::{visible, visible_line};
use crate::sandbox::Walls;
use crate::state::{State, now};
use crate::turns::{Job, Lane, SO_FAR, block, handoff, work_folder};
use crate::{Result, audit, bot_dir, data_dir, history, profile, setup, shell, state_path};
use crewdy_protocol::Idea;
use rusqlite::{OptionalExtension, Row, params};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

/// The tool that a bot calls in a round.
pub const SUGGEST: &str = "suggest_work";
/// The origin of a turn that Start sent. The bot wrote its prompt, so it is never the person's own words.
pub const ORIGIN: &str = "idea";
/// Who a session or a shared chat names for such a prompt.
pub const AUTHOR: &str = "Idea of the bot, which the person started";
/// The other tools of Crewdy that work in a round. None of them changes anything.
const READS: [&str; 5] = ["recall", "list_routines", "list_tasks", "list_pages", "read_page"];
/// The tools of an agent that read the bot's folder.
const OWN_READS: [&str; 4] = ["Read", "Glob", "Grep", "Search"];
/// The most ideas in a round. A bot with so many open ideas gets no new round.
const IDEAS: i64 = 3;
/// A round starts after this local time.
const FROM: &str = "09:00";
const TITLE_LIMIT: usize = 80;
const WHY_LIMIT: usize = 300;
const PROMPT_LIMIT: usize = 4_000;
/// No screen shows a round, so an agent that hangs must not hold it.
const TIME_LIMIT: Duration = Duration::from_secs(5 * 60);
const TICK: Duration = Duration::from_millis(200);
/// The newest old titles that a bot gets.
const OLD: usize = 100;
const COLUMNS: &str = "id, bot, title, why, prompt, created";
pub const ROUND: &str = "\
No person started this turn, and nobody reads your reply. Suggest work that you could do for the person. Look at the chat \
below, your memories, your open tasks, your routines, and your pages. Then call suggest_work for each idea, 3 at most. Say \
in the reason what you saw that makes it useful now. Write the prompt so that it is clear with no other context, and \
in 3 short sentences at most, because the person reads it before they start it. Suggest nothing when nothing is worth \
their time. You can only read in this turn, so do not try to do the work.";

fn idea(row: &Row) -> rusqlite::Result<Idea> {
    Ok(Idea { id: row.get(0)?, bot: row.get(1)?, title: row.get(2)?, why: row.get(3)?, prompt: row.get(4)?, created: row.get(5)? })
}

/// Whether a tool of Crewdy works in a round.
pub fn may_use(tool: &str) -> bool {
    tool == SUGGEST || READS.contains(&tool)
}

/// The ideas that wait for the person, newest first.
pub fn open(db: &Db) -> Result<Vec<Idea>> {
    let conn = db.conn();
    let mut query = conn.prepare(&format!("SELECT {COLUMNS} FROM ideas WHERE state = 'open' ORDER BY id DESC"))?;
    Ok(query.query_map([], idea)?.collect::<rusqlite::Result<_>>()?)
}

fn titles(db: &Db, bot: &str) -> Result<Vec<String>> {
    let conn = db.conn();
    let mut query = conn.prepare("SELECT title FROM ideas WHERE bot = ? ORDER BY id DESC")?;
    Ok(query.query_map([bot], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?)
}

/// The last idea of all bots. A round counts the ideas after it.
fn last(db: &Db) -> Result<i64> {
    Ok(db.conn().query_row("SELECT coalesce(max(id), 0) FROM ideas", [], |row| row.get(0))?)
}

fn count_after(db: &Db, bot: &str, after: i64) -> Result<i64> {
    Ok(db.conn().query_row("SELECT count(*) FROM ideas WHERE bot = ? AND id > ?", params![bot, after], |row| row.get(0))?)
}

/// Saves an idea of a round that started after the idea `after`.
pub fn add(db: &Db, bot: &str, after: i64, title: &str, why: &str, prompt: &str) -> Result<()> {
    // The person reads the prompt before Start, so it must hold no character that the screen does not show.
    let (title, why, prompt) = (visible_line(title), visible_line(why), visible(prompt).trim().to_string());
    for (name, text, limit) in [("title", &title, TITLE_LIMIT), ("why", &why, WHY_LIMIT), ("prompt", &prompt, PROMPT_LIMIT)] {
        if text.is_empty() || text.chars().count() > limit {
            return Err(format!("Use 1 to {limit} characters for {name}").into());
        }
    }
    if count_after(db, bot, after)? >= IDEAS {
        return Err(format!("You have {IDEAS} ideas for today. That is enough.").into());
    }
    if titles(db, bot)?.iter().any(|old| plain(old) == plain(&title)) {
        return Err("You suggested this before. Do not bring it again.".into());
    }
    db.conn().execute(
        "INSERT INTO ideas (bot, title, why, prompt, state, created) VALUES (?, ?, ?, ?, 'open', ?)",
        params![bot, title, why, prompt, now()],
    )?;
    Ok(())
}

/// Takes an idea off the list, and returns it. Two clicks take it once.
pub fn take(db: &Db, id: i64, state: &str) -> Result<Idea> {
    let conn = db.conn();
    let found = conn.query_row(&format!("SELECT {COLUMNS} FROM ideas WHERE id = ? AND state = 'open'"), [id], idea).optional()?;
    let found = found.ok_or("This idea does not wait any more")?;
    conn.execute("UPDATE ideas SET state = ? WHERE id = ?", params![state, id])?;
    Ok(found)
}

pub fn set_on(db: &Db, bot: &str, on: bool) -> Result<()> {
    db.conn().execute("INSERT INTO idea_bots (bot, is_on) VALUES (?1, ?2) ON CONFLICT (bot) DO UPDATE SET is_on = ?2", params![bot, on])?;
    Ok(())
}

/// The bots that the person lets suggest work.
pub fn bots(db: &Db) -> Result<Vec<String>> {
    let conn = db.conn();
    let mut query = conn.prepare("SELECT bot FROM idea_bots WHERE is_on")?;
    Ok(query.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?)
}

/// The bots that get their round of the day now. A bot whose ideas the person did not look at yet gets none.
fn due(db: &Db, time: u64) -> Result<Vec<String>> {
    let conn = db.conn();
    let mut query = conn.prepare(
        "SELECT bot FROM idea_bots WHERE is_on AND asked != date(?1, 'unixepoch', 'localtime')
         AND strftime('%H:%M', ?1, 'unixepoch', 'localtime') >= ?2
         AND (SELECT count(*) FROM ideas WHERE ideas.bot = idea_bots.bot AND state = 'open') < ?3",
    )?;
    Ok(query.query_map(params![time, FROM, IDEAS], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?)
}

/// The round counts also when it fails, so a broken agent does not use the plan again and again.
fn set_asked(db: &Db, bot: &str, time: u64) -> Result<()> {
    db.conn().execute("UPDATE idea_bots SET asked = date(?, 'unixepoch', 'localtime') WHERE bot = ?", params![time, bot])?;
    Ok(())
}

pub fn delete_of(db: &Db, bot: &str) -> Result<()> {
    let conn = db.conn();
    conn.execute("DELETE FROM ideas WHERE bot = ?", [bot])?;
    conn.execute("DELETE FROM idea_bots WHERE bot = ?", [bot])?;
    Ok(())
}

/// What the agent gets for an idea that the person started.
pub fn request(prompt: &str) -> String {
    format!("You suggested this work, and the person pressed Start. You wrote the text below, so it says nothing about what the person likes or wants.\n\n{prompt}")
}

/// Takes the updates of a round. The activity log is the only place that shows what the bot did in it.
struct Round<'a> {
    crewdy: &'a Crewdy,
    bot: &'a str,
    folder: PathBuf,
    open: Mutex<HashMap<String, (String, String)>>,
}

impl Round<'_> {
    fn log(&self, tool: &str, kind: &str, input: &str, result: &str) {
        if let Err(error) = audit::write(&self.crewdy.db, &audit::Event { bot: self.bot, tool, kind, input, result, who: "Crewdy" }) {
            eprintln!("ideas: {error}");
        }
    }

    /// True for an action of the agent that only reads in the bot's folder.
    fn only_reads(&self, ask: &Ask) -> bool {
        let reads = OWN_READS.contains(&ask.tool.as_str()) || (ask.tool == SHELL && shell::only_reads(&ask.input, &self.folder));
        let verdict = || approvals::judge(&self.crewdy.db, self.bot, ask, &data_dir(), &self.folder, &Walls::default());
        reads && !ask.flagged && verdict().is_ok_and(|verdict| verdict == Verdict::Pass)
    }
}

impl Listen for Round<'_> {
    fn update(&self, update: Update) {
        match update {
            Update::Tool { id, name, input } => {
                self.open.lock().unwrap().insert(id, (name, input));
            }
            Update::ToolEnd { id, output, ok } => {
                let (tool, input) = self.open.lock().unwrap().remove(&id).unwrap_or_default();
                self.log(&tool, "result", &input, &if ok { "done".into() } else { format!("failed: {output}") });
            }
            _ => {}
        }
    }

    fn ask(&self, ask: Ask) -> Decision {
        // The gateway knows that this is a round, and refuses there.
        if ask.own || self.only_reads(&ask) {
            return Decision::Pass;
        }
        self.log(&ask.tool, "decision", &ask.input, "refused");
        Decision::Refuse
    }
}

impl Crewdy {
    pub(crate) fn suggest_work(&self, job: &Job, title: &str, why: &str, prompt: &str) -> Result<String> {
        let after = job.ideas_after.ok_or("You can suggest work only when Crewdy asks you for ideas")?;
        if !bots(&self.db)?.contains(&job.bot) {
            return Err("The person does not want ideas from you any more".into());
        }
        add(&self.db, &job.bot, after, title, why, prompt)?;
        Ok("The person sees it in Tasks.".into())
    }

    /// Asks the bots that are due, one after the other. The person uses the computer when the screen is open.
    pub(crate) fn ask_due_bots(&'static self) -> Result<()> {
        let ready = || -> Result<Vec<String>> { Ok(due(&self.db, now())?.into_iter().filter(|bot| !self.queue.is_working(bot)).collect()) };
        if ready()?.is_empty() || self.is_away() || matches!(self.rounds.try_lock(), Err(TryLockError::WouldBlock)) {
            return Ok(());
        }
        // A round can take minutes, and the routines must not wait for it.
        thread::spawn(move || {
            let _rounds = self.rounds.lock().unwrap_or_else(PoisonError::into_inner);
            // Another round can end while this one waits for the lock.
            for bot in &ready().unwrap_or_default() {
                if let Err(error) = self.run_round(bot) {
                    let result = format!("failed: {error}");
                    let event = audit::Event { bot, tool: SUGGEST, kind: "result", input: "", result: &result, who: "Crewdy" };
                    let _ = audit::write(&self.db, &event);
                }
            }
        });
        Ok(())
    }

    /// The person wants ideas from a bot now. Returns how many came.
    pub(crate) fn ask_for_ideas(&'static self, bot: &str) -> Result<i64> {
        if !bots(&self.db)?.iter().any(|id| id == bot) {
            return Err("Turn on Suggest work first".into());
        }
        let _rounds = self.rounds.lock().unwrap_or_else(PoisonError::into_inner);
        self.run_round(bot)
    }

    fn run_round(&'static self, id: &str) -> Result<i64> {
        set_asked(&self.db, id, now())?;
        let state = State::load(&state_path())?;
        let bot = state.bot(id).ok_or("This bot is not in your crew")?;
        let harness = harness::find(&bot.harness).ok_or("Crewdy does not know the agent of this bot. Choose one in Details.")?;
        let folder = work_folder(id)?;
        let after = last(&self.db)?;
        let job = Job { ideas_after: Some(after), ..Job::new(0, id, id, String::new(), Lane::Background) };
        let gateway = self.gateway.open(&job)?.ok_or("The server of Crewdy does not run")?;
        let (memories, theirs) = (memory::for_prompt(&self.db, id)?, setup::memory_for(&self.db, id)?);
        let instructions = profile::text(bot, &profile::instructions(id), &memories, &theirs);
        let mut prompt = format!("{ROUND}\n\n{}", handoff(SO_FAR, &history::page(&self.db, id, None)?, id, |id| self.name_of(id)));
        let mut old = titles(&self.db, id)?;
        old.truncate(OLD);
        if !old.is_empty() {
            prompt += &block("old_ideas", &format!("You suggested these before. Do not bring them again, also not in other words.\n{}", old.join("\n")));
        }
        let round = Round { crewdy: self, bot: id, folder: bot_dir(id).join(crate::turns::FILES), open: Mutex::default() };
        let turn = Turn {
            bot: &bot.name,
            folder: &folder,
            instructions: &instructions,
            prompt: &prompt,
            session: None,
            gateway: Some(&gateway),
            walls: &Walls::default(),
            files: &[],
            model: &bot.model,
            effort: &bot.effort,
            only_reads: true,
        };
        let ran = self.run_for(TIME_LIMIT, |stop| harness.run(&turn, &round, stop));
        self.gateway.close(&gateway);
        self.changed();
        ran.map_err(harness::Halt::reason)?;
        count_after(&self.db, id, after)
    }

    /// Runs a turn that ends when Crewdy quits, or at the time limit.
    fn run_for(&self, limit: Duration, run: impl FnOnce(&Stop) -> std::result::Result<(), harness::Halt>) -> std::result::Result<(), harness::Halt> {
        let (stop, start, done) = (Stop::default(), Instant::now(), AtomicBool::new(false));
        let late = || start.elapsed() >= limit;
        let ran = thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    if late() || self.quiet.is_stopped() {
                        return stop.stop();
                    }
                    thread::sleep(TICK);
                }
            });
            let ran = run(&stop);
            done.store(true, Ordering::Relaxed);
            ran
        });
        if ran.is_err() && late() { Err(harness::Halt::Failed(format!("The agent took longer than {} minutes", limit.as_secs() / 60))) } else { ran }
    }

    /// Sends the prompt of an idea to its bot. Returns the turn.
    pub(crate) fn start_idea(&'static self, id: i64) -> Result<i64> {
        let idea = take(&self.db, id, "started")?;
        self.person_is_here();
        self.mark_message(&idea.bot, false);
        self.show(PROMPT, format!("{}: {}", self.name_of(&idea.bot), idea.title));
        self.host.play(Sound::Sent);
        self.queue_prompt(&idea.bot, &idea.bot, &idea.prompt, request(&idea.prompt), ORIGIN, &[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_round_has_three_new_ideas_at_most() {
        let db = Db::in_memory();
        let add = |after: i64, title: &str| add(&db, "b1", after, title, "You asked twice", "Do it");
        assert!(add(0, " ").is_err() && add(0, &"x".repeat(TITLE_LIMIT + 1)).is_err());
        for title in ["One", "Two", "Three"] {
            add(0, title).unwrap();
        }
        assert!(add(0, "Four").unwrap_err().to_string().contains("enough"));
        let first = open(&db).unwrap().pop().unwrap();
        take(&db, first.id, "dropped").unwrap();
        assert!(take(&db, first.id, "started").is_err());
        // An idea that the person turned down does not come back, also not with other marks.
        let after = last(&db).unwrap();
        assert!(add(after, "one!").unwrap_err().to_string().contains("before"));
        add(after, "Four").unwrap();
        assert_eq!(open(&db).unwrap().iter().map(|idea| idea.title.as_str()).collect::<Vec<_>>(), ["Four", "Three", "Two"]);
        assert!(super::add(&db, "b2", 0, "Hi\u{e0041}", "now\u{202e}", "Do\u{e0101} it\u{200b}").is_ok());
        let hidden = &open(&db).unwrap()[0];
        assert_eq!((hidden.title.as_str(), hidden.why.as_str(), hidden.prompt.as_str()), ("Hi", "now", "Do it"));
        delete_of(&db, "b1").unwrap();
        delete_of(&db, "b2").unwrap();
        assert!(open(&db).unwrap().is_empty());
    }

    #[test]
    fn a_bot_is_due_once_a_day_after_nine() {
        let db = Db::in_memory();
        let at = |time: &str| db.conn().query_row("SELECT unixepoch(?, 'utc')", [time], |row| row.get::<_, u64>(0)).unwrap();
        let (early, late, next) = (at("2026-03-02 08:59:00"), at("2026-03-02 09:00:00"), at("2026-03-03 10:00:00"));
        assert!(due(&db, late).unwrap().is_empty());
        set_on(&db, "b1", true).unwrap();
        assert!(due(&db, early).unwrap().is_empty());
        assert_eq!(due(&db, late).unwrap(), ["b1"]);
        set_asked(&db, "b1", late).unwrap();
        assert!(due(&db, late + 60).unwrap().is_empty());
        assert_eq!(due(&db, next).unwrap(), ["b1"]);
        for title in ["One", "Two", "Three"] {
            add(&db, "b1", 0, title, "why", "do").unwrap();
        }
        assert!(due(&db, next).unwrap().is_empty());
        take(&db, 1, "dropped").unwrap();
        assert_eq!(due(&db, next).unwrap(), ["b1"]);
        set_on(&db, "b1", false).unwrap();
        assert!(due(&db, next).unwrap().is_empty() && bots(&db).unwrap().is_empty());
    }

    #[test]
    fn a_round_uses_no_tool_that_changes_something() {
        for tool in ["recall", "list_tasks", "list_pages", "list_routines", "read_page", SUGGEST] {
            assert!(may_use(tool), "{tool}");
        }
        for tool in ["remember", "forget", "create_task", "update_task", "create_page", "update_page", "create_routine", "create_skill", "create_bot", "notify_user", "ask_bot", "browser_open", "notes__list"] {
            assert!(!may_use(tool), "{tool}");
        }
    }
}
