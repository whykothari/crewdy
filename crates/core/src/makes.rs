//! What a bot can add to Crewdy: a skill for itself, and another bot. Text that the bot read can be behind both, so the
//! person sees the full text first and says yes.

use crate::api::Crewdy;
use crate::db::Db;
use crate::redact::{visible, visible_line};
use crate::state::{State, now};
use crate::turns::Job;
use crate::{Result, chats, history, profile, sandbox, setup, skills, state_path};
use crewdy_protocol::{Sandbox, Skill};
use rusqlite::params;

/// The most new bots that bots make in a day.
const BOTS_A_DAY: i64 = 5;
const DAY: u64 = 24 * 60 * 60;

fn made_today(db: &Db, time: u64) -> Result<i64> {
    Ok(db.conn().query_row("SELECT count(*) FROM made_bots WHERE created > ?", [time.saturating_sub(DAY)], |row| row.get(0))?)
}

fn check_day(db: &Db) -> Result<()> {
    if made_today(db, now())? >= BOTS_A_DAY {
        return Err(format!("Bots made {BOTS_A_DAY} new bots in the last day, and that is the most. The person can add one with Add a bot.").into());
    }
    Ok(())
}

impl Crewdy {
    fn check_new_skill(&self, skill: &Skill) -> Result<()> {
        skills::check(skill)?;
        if skills::exists(&skill.name) || setup::all_skills(&self.db)?.iter().any(|known| known.name == skill.name) {
            return Err(format!("A skill with the name {} exists already, and you cannot change it. Use another name.", skill.name).into());
        }
        Ok(())
    }

    /// Saves a skill that only this bot can run.
    pub(crate) fn make_skill(&'static self, job: &Job, tool: &str, name: &str, about: &str, instructions: &str) -> Result<String> {
        let skill = Skill {
            name: name.trim().into(),
            description: visible_line(about),
            instructions: visible(instructions).trim().into(),
            bots: vec![job.bot.clone()],
            on: true,
            ..Skill::default()
        };
        self.check_new_skill(&skill)?;
        let bot = self.name_of(&job.bot);
        self.ask_first(job, tool, &format!("/{}\n{}\nOnly {bot} can run it at first.\n\n{}", skill.name, skill.description, skill.instructions))?;
        // The person can take a while, and another skill can get the name.
        self.check_new_skill(&skill)?;
        skills::save(&self.db, &skill)?;
        Ok(format!("Saved the skill {0}. Only you can run it, when the person writes /{0}. They can give it to more bots in Settings, Skills.", skill.name))
    }

    fn check_new_bot(&self, name: &str) -> Result<String> {
        let name = State::load(&state_path())?.check_name("", name)?;
        chats::check_free(&self.db, "", &name)?;
        check_day(&self.db)?;
        Ok(name)
    }

    /// Makes a bot with the agent of the bot that asks, the closest limits, no app, and no memory that belongs to one bot.
    pub(crate) fn make_bot(&'static self, job: &Job, tool: &str, name: &str, role: &str, instructions: &str) -> Result<String> {
        let (role, instructions) = (visible_line(role), visible(instructions).trim().to_string());
        let name = self.check_new_bot(name)?;
        let role = profile::check_role(&role)?;
        profile::check_instructions(&instructions)?;
        if role.is_empty() || instructions.is_empty() {
            return Err("Give the new bot a role and instructions".into());
        }
        let maker = self.name_of(&job.bot);
        self.ask_first(job, tool, &format!("{name}\nRole: {role}\nIt uses the agent of {maker}, with strict limits and no apps.\n\n{instructions}"))?;
        self.check_new_bot(&name)?;
        let mut id = String::new();
        self.change_state(|state| {
            let harness = state.bot(&job.bot).ok_or("This bot is not in the crew any more")?.harness.clone();
            id = state.add_bot(&name, &harness)?;
            let bot = state.bot_mut(&id)?;
            bot.role.clone_from(&role);
            bot.sandbox = Some(Sandbox { preset: sandbox::STRICT.into(), sites: Vec::new(), folders: Vec::new() });
            Ok(())
        })?;
        self.db.conn().execute("INSERT INTO made_bots (bot, author, created) VALUES (?, ?, ?)", params![id, job.bot, now()])?;
        profile::save_instructions(&id, &instructions)?;
        history::note(&self.db, &id, &id, &format!("{maker} made this bot, and you said yes."))?;
        self.changed();
        Ok(format!("Made the bot {name} ({id}). The chat shows a card that opens it, so give only a short summary."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bots_make_five_bots_in_a_day() {
        let db = Db::in_memory();
        for age in [0, 0, 0, 0, DAY + 1] {
            db.conn().execute("INSERT INTO made_bots (bot, author, created) VALUES ('b2', 'b1', ?)", [now() - age]).unwrap();
        }
        check_day(&db).unwrap();
        db.conn().execute("INSERT INTO made_bots (bot, author, created) VALUES ('b2', 'b1', ?)", [now()]).unwrap();
        assert!(check_day(&db).unwrap_err().to_string().contains("5 new bots"));
    }
}
