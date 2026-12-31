//! Finds lasting facts in what the person wrote, after a few messages. It reads only the person's own messages, never
//! the replies or the pages that a bot read. The bot's own agent does the work, on the person's plan, with every tool
//! refused. Crewdy checks each quote itself, and a second run of the agent checks each fact.

use crate::api::Crewdy;
use crate::approvals::Ask;
use crate::db::Db;
use crate::harness::{self, Decision, Harness, Listen, Turn, Update};
use crate::memory::{self, New};
use crate::sandbox::Walls;
use crate::state::State;
use crate::{Result, bot_dir, settings, state_path};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use std::path::Path;
use std::sync::Mutex;

/// The person's messages that make one round worth its cost.
const MESSAGES: usize = 6;
/// A round reads this many of the newest messages, and each one up to a length.
const NEWEST: usize = 40;
const MESSAGE_LIMIT: usize = 1_000;
const FACTS: usize = 3;
const ROLE: &str = "You sort notes. You have no tools. You answer with JSON only, with no other text.";

#[derive(Debug, Deserialize)]
struct Fact {
    text: String,
    evidence: String,
}

/// Collects the text of a run, and refuses every action.
#[derive(Default)]
struct Quiet(Mutex<String>);

impl Listen for Quiet {
    fn update(&self, update: Update) {
        if let Update::Text(text) = update {
            self.0.lock().unwrap().push_str(&text);
        }
    }

    fn ask(&self, _ask: Ask) -> Decision {
        Decision::Refuse
    }
}

/// The JSON list in a reply, which can have a code fence around it.
pub fn json_list<T: for<'a> Deserialize<'a>>(reply: &str) -> Vec<T> {
    reply
        .find('[')
        .zip(reply.rfind(']'))
        .filter(|(start, end)| start < end)
        .and_then(|(start, end)| serde_json::from_str(&reply[start..=end]).ok())
        .unwrap_or_default()
}

/// The person's messages to a bot after the last round, and the turn of the newest one.
fn new_messages(db: &Db, bot: &str) -> Result<(Vec<String>, i64)> {
    let conn = db.conn();
    let done: i64 = conn.query_row("SELECT turn FROM learned WHERE bot = ?", [bot], |row| row.get(0)).optional()?.unwrap_or(0);
    let mut query = conn.prepare("SELECT id, prompt FROM turns WHERE bot = ? AND origin = 'user' AND id > ? ORDER BY id")?;
    let rows: Vec<(i64, String)> =
        query.query_map(params![bot, done], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    let last = rows.last().map_or(done, |row| row.0);
    let mut messages: Vec<String> =
        rows.iter().map(|(_, prompt)| memory::own_words(prompt).trim().chars().take(MESSAGE_LIMIT).collect()).collect();
    messages.retain(|text| !text.is_empty());
    messages.drain(..messages.len().saturating_sub(NEWEST));
    Ok((messages, last))
}

fn find_prompt(messages: &[String], known: &str) -> String {
    format!(
        "Below are messages that a person wrote to an assistant. Find lasting facts about the person that help in later \
         chats, such as likes, people, places, and work. Leave out one-time tasks, passwords, health, and money.\n\
         Known already:\n{known}\n\nMessages:\n{}\n\n\
         Answer with a JSON list of at most {FACTS}: [{{\"text\": \"one short sentence\", \"evidence\": \"the exact words \
         copied from one message\"}}]. Answer [] when there is no new fact.",
        messages.iter().map(|message| format!("- {}", message.replace('\n', " "))).collect::<Vec<_>>().join("\n")
    )
}

fn check_prompt(facts: &[Fact]) -> String {
    let lines: Vec<String> =
        facts.iter().map(|fact| format!("- Fact: {} | The person wrote: \"{}\"", fact.text, fact.evidence)).collect();
    format!(
        "For each line, is the fact plainly what the person wrote about themselves, and will it stay true for months?\n{}\n\n\
         Answer with a JSON list of true or false, one for each line, in order.",
        lines.join("\n")
    )
}

impl Crewdy {
    pub(crate) fn ask_for(&self, bot: &str, harness: &dyn Harness, prompt: &str) -> Result<String> {
        let folder = bot_dir(bot).join("notes");
        // A deleted bot has no folder, and this must not bring it back.
        if !folder.exists() {
            std::fs::create_dir(&folder)?;
        }
        self.ask_quietly(&folder, harness, prompt)
    }

    /// Lets an agent answer a prompt in an empty folder, with every tool refused.
    pub(crate) fn ask_quietly(&self, folder: &Path, harness: &dyn Harness, prompt: &str) -> Result<String> {
        let quiet = Quiet::default();
        let turn = Turn { bot: "", folder, instructions: ROLE, prompt, session: None, gateway: None, walls: &Walls::default(), files: &[], model: "", effort: "", only_reads: true };
        harness.run(&turn, &quiet, &self.quiet).map_err(|halt| format!("{halt:?}"))?;
        Ok(quiet.0.into_inner().unwrap())
    }

    /// Learns from the last messages to a bot, when there are enough of them.
    pub(crate) fn learn(&self, bot: &str) -> Result<()> {
        let (messages, last) = new_messages(&self.db, bot)?;
        let on = settings::load().learn_memories;
        if messages.len() < MESSAGES && on {
            return Ok(());
        }
        // What the person wrote while this was off stays out. The round counts also when it fails, so a broken agent does not run again after each message.
        self.db.conn().execute("INSERT OR REPLACE INTO learned (bot, turn) VALUES (?, ?)", params![bot, last])?;
        if !on {
            return Ok(());
        }
        let state = State::load(&state_path())?;
        let Some(harness) = state.bot(bot).and_then(|bot| harness::find(&bot.harness)) else {
            return Ok(());
        };
        let known = memory::for_prompt(&self.db, bot)?;
        let mut facts: Vec<Fact> = json_list(&self.ask_for(bot, harness, &find_prompt(&messages, &known))?);
        facts.retain(|fact| memory::is_quote(&fact.evidence, messages.iter().map(String::as_str)));
        facts.truncate(FACTS);
        if facts.is_empty() {
            return Ok(());
        }
        let good: Vec<bool> = json_list(&self.ask_for(bot, harness, &check_prompt(&facts))?);
        for (fact, _) in facts.iter().zip(good).filter(|(_, good)| *good) {
            memory::add(&self.db, &New { text: &fact.text, bot: None, author: "learned", source: bot, evidence: &fact.evidence, confirmed: true, turn: 0 })?;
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
    fn a_reply_with_a_fence_still_reads() {
        let facts: Vec<Fact> = json_list("```json\n[{\"text\": \"Has a dog\", \"evidence\": \"my dog\"}]\n```");
        assert_eq!(facts[0].text, "Has a dog");
        assert!(json_list::<Fact>("none").is_empty() && json_list::<bool>("] [").is_empty());
        assert_eq!(json_list::<bool>("[true, false]"), [true, false]);
    }

    #[test]
    fn a_round_reads_only_new_messages_of_the_person() {
        let db = Db::in_memory();
        history::add(&db, "b1", "b1", "user", "one", "done").unwrap();
        history::add(&db, "b1", "b1", "routine:1", "not me", "done").unwrap();
        history::add(&db, "b1", "b1", "user", "Attached file a.txt:\n```\nI like tea\n```", "done").unwrap();
        history::add(&db, "b1", "b1", "user", "> I like coffee", "done").unwrap();
        let (messages, last) = new_messages(&db, "b1").unwrap();
        assert_eq!(messages, ["one"]);
        db.conn().execute("INSERT INTO learned (bot, turn) VALUES ('b1', ?)", [last]).unwrap();
        history::add(&db, "b1", "b1", "user", "two", "done").unwrap();
        assert_eq!(new_messages(&db, "b1").unwrap().0, ["two"]);
    }
}
