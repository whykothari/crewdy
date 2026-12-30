//! Agents outside Crewdy that talk to a bot, such as Claude Code in a terminal. Each one has its own token, its own
//! bots, and a level. What it asks is never the person's word: the bot works on it with the authority of a bot, and each
//! action that needs a yes still goes to the person.

use crate::api::Crewdy;
use crate::db::Db;
use crate::delegate::request;
use crate::gateway::tool;
use crate::state::{State, now};
use crate::turns::{Job, Lane};
use crate::{Result, audit, gateway, hash, history, new_token, platform, state_path};
use crewdy_protocol::OutsideAgent;
use rusqlite::{OptionalExtension, Row, params};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// `Exchange::origin` of a turn that an outside agent asked for starts with this. The name of the agent
/// follows. The database has its ID before the name, because another agent can get the same name later.
pub const ORIGIN: &str = "outside:";
/// The name that holds the token in the config of the outside agent.
pub const TOKEN_VAR: &str = "CREWDY_TOKEN";
const READ: &str = "read";
const ASK: &str = "ask";
const NAME_LIMIT: usize = 40;
const TASK_LIMIT: usize = 8_000;
const HOUR: Duration = Duration::from_secs(60 * 60);
const ASKS_AN_HOUR: usize = 30;
const CALLS_AN_HOUR: usize = 600;
/// An agent gives up on a tool after about a minute, so a longer answer comes from `bot_status`.
const WAIT: Duration = Duration::from_secs(45);
const LOOK: Duration = Duration::from_millis(250);

/// The origin of a turn as the window and the bots see it, with no ID in it.
pub fn shown(origin: String) -> String {
    let named = origin.strip_prefix(ORIGIN).and_then(|rest| rest.split_once(':'));
    let named = named.filter(|(id, _)| id.bytes().all(|byte| byte.is_ascii_digit())).map(|(_, name)| format!("{ORIGIN}{name}"));
    named.unwrap_or(origin)
}

/// The calls of each outside agent in the last hour.
#[derive(Default)]
pub struct Limits(Mutex<HashMap<(i64, bool), Vec<Instant>>>);

impl Limits {
    /// Counts one call, or refuses it.
    fn count(&self, agent: i64, asks: bool) -> Result<()> {
        let limit = if asks { ASKS_AN_HOUR } else { CALLS_AN_HOUR };
        let mut all = self.0.lock().unwrap();
        let calls = all.entry((agent, asks)).or_default();
        calls.retain(|time| time.elapsed() < HOUR);
        if calls.len() >= limit {
            return Err(format!("You reached the limit of {limit} calls in an hour. Try again later.").into());
        }
        calls.push(Instant::now());
        Ok(())
    }
}

fn agent(row: &Row) -> rusqlite::Result<OutsideAgent> {
    let bots: String = row.get(3)?;
    Ok(OutsideAgent {
        id: row.get(0)?,
        name: row.get(1)?,
        level: row.get(2)?,
        bots: serde_json::from_str(&bots).unwrap_or_default(),
        created: row.get(4)?,
        used: row.get(5)?,
        on: row.get(6)?,
    })
}

const COLUMNS: &str = "id, name, level, bots, created, used, is_on";

pub fn list(db: &Db) -> Result<Vec<OutsideAgent>> {
    let conn = db.conn();
    let mut query = conn.prepare(&format!("SELECT {COLUMNS} FROM outside_agents ORDER BY name"))?;
    Ok(query.query_map([], agent)?.collect::<rusqlite::Result<_>>()?)
}

fn check_level(level: &str) -> Result<()> {
    if [READ, ASK].contains(&level) { Ok(()) } else { Err("Use read or ask".into()) }
}

/// Adds an agent, and returns its token. Crewdy keeps only a hash, so it can show the token only now.
pub fn add(db: &Db, name: &str, level: &str, bots: &[String]) -> Result<String> {
    check_level(level)?;
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > NAME_LIMIT {
        return Err(format!("Use 1 to {NAME_LIMIT} characters for the name").into());
    }
    let token = new_token()?;
    db.conn()
        .execute(
            "INSERT INTO outside_agents (name, token, level, bots, created) VALUES (?, ?, ?, ?, ?)",
            params![name, hash::hex(token.as_bytes()), level, serde_json::to_string(bots)?, now()],
        )
        .map_err(|_| "You have an outside agent with this name")?;
    Ok(token)
}

pub fn change(db: &Db, id: i64, level: &str, bots: &[String], on: bool) -> Result<()> {
    check_level(level)?;
    let changed = db
        .conn()
        .execute("UPDATE outside_agents SET level = ?, bots = ?, is_on = ? WHERE id = ?", params![level, serde_json::to_string(bots)?, on, id])?;
    if changed == 1 { Ok(()) } else { Err("Crewdy has no such outside agent".into()) }
}

/// Ends the access of an agent at once, because each call looks for its token.
pub fn remove(db: &Db, id: i64) -> Result<()> {
    db.conn().execute("DELETE FROM outside_agents WHERE id = ?", [id])?;
    Ok(())
}

/// The agent of a token, when it is on. A hash of 256 random bits needs no slow compare.
pub fn by_token(db: &Db, token: &str) -> Result<Option<OutsideAgent>> {
    let conn = db.conn();
    let hash = hash::hex(token.as_bytes());
    conn.execute("UPDATE outside_agents SET used = ? WHERE token = ? AND is_on", params![now(), hash])?;
    let found = conn.query_row(&format!("SELECT {COLUMNS} FROM outside_agents WHERE token = ? AND is_on"), [&hash], agent);
    Ok(found.optional()?)
}

/// What an outside agent can call.
pub fn tools(agent: &OutsideAgent) -> Vec<Value> {
    let bot = ("bot", "string", "The name of the bot.");
    let mut tools = vec![
        tool("list_bots", "List the Crewdy bots that you can reach, with their roles and what they do now.", &[], &[]),
        tool(
            "bot_status",
            "See what a bot does now, or get the answer to a request that took longer.",
            &[bot, ("id", "integer", "The number that ask_bot gave. Leave it out to see only what the bot does.")],
            &["bot"],
        ),
    ];
    // Some agents run a tool that only reads with no question.
    for tool in &mut tools {
        tool["annotations"] = json!({"readOnlyHint": true});
    }
    if agent.level == ASK {
        tools.push(tool(
            "ask_bot",
            "Give a Crewdy bot a task and get its answer. Write all that it needs, because it does not see your chat. The person must approve its risky steps.",
            &[bot, ("task", "string", "What it must do and what it must answer.")],
            &["bot", "task"],
        ));
    }
    tools
}

impl Crewdy {
    /// The commands that add Crewdy to Claude Code and to Codex, with the token of a new agent.
    pub(crate) fn add_outside_agent(&self, name: &str, level: &str, bots: &[String]) -> Result<Value> {
        let token = add(&self.db, name, level, bots)?;
        let program = platform::own_program()?.display().to_string().replace('\'', "'\\''");
        self.changed();
        Ok(json!({
            "token": token,
            "claude": format!("claude mcp add crewdy --scope user -e {TOKEN_VAR}={token} -- '{program}' mcp"),
            "codex": format!("codex mcp add crewdy --env {TOKEN_VAR}={token} -- '{program}' mcp"),
        }))
    }

    pub(crate) fn call_outside(&'static self, agent: &OutsideAgent, name: &str, input: &Value) -> Result<String> {
        let result = self.limits.count(agent.id, name == ASK_BOT).and_then(|()| self.outside_tool(agent, name, input));
        let bot = self.outside_bot(agent, input).map(|(id, _)| id).unwrap_or_default();
        let task = input["task"].as_str().unwrap_or_default();
        let outcome = result.as_ref().map_or_else(|error| format!("failed: {error}"), |_| "done".into());
        audit::write(&self.db, &audit::Event { bot: &bot, tool: name, kind: "result", input: task, result: &outcome, who: &agent.name })?;
        result
    }

    /// The ID and the name of the bot that a call names, when the agent can reach it.
    fn outside_bot(&self, agent: &OutsideAgent, input: &Value) -> Result<(String, String)> {
        let name = input["bot"].as_str().unwrap_or_default().trim();
        let state = State::load(&state_path())?;
        let mut bots = agent.bots.iter().filter_map(|id| state.bot(id));
        let bot = bots.find(|bot| bot.name.eq_ignore_ascii_case(name)).ok_or_else(|| format!("You can reach no bot with the name {name}"))?;
        Ok((bot.id.clone(), bot.name.clone()))
    }

    fn outside_tool(&'static self, agent: &OutsideAgent, name: &str, input: &Value) -> Result<String> {
        let does = |bot: &str| if self.queue.is_working(bot) { "works now" } else { "is free" };
        match name {
            "list_bots" => {
                let state = State::load(&state_path())?;
                let bots = agent.bots.iter().filter_map(|id| state.bot(id));
                let lines: Vec<String> = bots
                    .map(|bot| {
                        let role = if bot.role.is_empty() { String::new() } else { format!(" ({})", bot.role) };
                        format!("- {}{role}: {}", bot.name, does(&bot.id))
                    })
                    .collect();
                Ok(if lines.is_empty() { "The person gave you no bot yet.".into() } else { lines.join("\n") })
            }
            "bot_status" => {
                let (id, bot) = self.outside_bot(agent, input)?;
                match input["id"].as_i64() {
                    Some(turn) => self.outside_answer(agent, &id, &bot, turn),
                    None => Ok(format!("{bot} {}.", does(&id))),
                }
            }
            ASK_BOT if agent.level == ASK => {
                let (id, bot) = self.outside_bot(agent, input)?;
                let task = input["task"].as_str().unwrap_or_default().trim();
                if task.is_empty() || task.chars().count() > TASK_LIMIT {
                    return Err(format!("Use 1 to {TASK_LIMIT} characters for the task").into());
                }
                let origin = format!("{ORIGIN}{}:{}", agent.id, agent.name);
                let turn = history::add(&self.db, &id, &id, &origin, task, "queued")?;
                let text = request(&shown(origin), task, |id| self.name_of(id));
                self.queue_job(Job::new(turn, &id, &id, text, Lane::Bot));
                self.outside_answer(agent, &id, &bot, turn)
            }
            _ => Err(format!("You cannot use {name}").into()),
        }
    }

    /// Waits a while for the answer to a request of this agent.
    fn outside_answer(&self, agent: &OutsideAgent, id: &str, bot: &str, turn: i64) -> Result<String> {
        let start = Instant::now();
        let origin = history::origin(&self.db, turn).unwrap_or_default();
        if !origin.starts_with(&format!("{ORIGIN}{}:", agent.id)) {
            return Err(NOT_THEIRS.into());
        }
        loop {
            let found = history::turn(&self.db, turn).map(|(_, found)| found);
            let found = found.ok().filter(|found| found.bot == id).ok_or(NOT_THEIRS)?;
            match found.status.as_str() {
                "done" => return Ok(found.answer),
                "failed" | "interrupted" => return Err(format!("{bot} could not finish: {}", found.error).into()),
                status if start.elapsed() >= WAIT => {
                    let why = if status == "waiting" { "waits for the person to approve a step" } else { "still works on it" };
                    return Ok(format!("{bot} {why}. Call bot_status with id {turn} to get the answer."));
                }
                _ => thread::sleep(LOOK),
            }
        }
    }
}

/// `crewdy mcp`: an MCP server on the standard input and output, for the config of an outside agent. It passes each
/// message on to the Crewdy that runs, with the token from that config.
pub fn pass_on() -> Result<()> {
    let token = std::env::var(TOKEN_VAR).map_err(|_| "Add Crewdy to your agent with the command from its Settings, Outside agents")?;
    let output = Arc::new(Mutex::new(std::io::stdout()));
    let calls: Vec<_> = std::io::stdin()
        .lines()
        .map_while(std::io::Result::ok)
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let (token, output) = (token.clone(), output.clone());
            // An answer of a bot can take long, and the agent can ask something else in between.
            thread::spawn(move || {
                let answer = passed(&token, &line);
                if !answer.is_empty() {
                    let mut output = output.lock().unwrap();
                    let _ = writeln!(output, "{answer}").and_then(|()| output.flush());
                }
            })
        })
        .collect();
    for call in calls {
        let _ = call.join();
    }
    Ok(())
}

/// The answer to one message, or an empty text when none is due.
fn passed(token: &str, line: &str) -> String {
    let problem = match gateway::find().and_then(|port| gateway::post(port, token, line).ok()) {
        Some((200..=299, answer)) => return answer,
        Some(_) => "Crewdy does not know this agent any more. Add it again in Settings, Outside agents.",
        None => "Crewdy is not open. Open it first.",
    };
    let id = serde_json::from_str::<Value>(line).ok().and_then(|message| message.get("id").cloned());
    id.map_or(String::new(), |id| json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": problem}}).to_string())
}

const ASK_BOT: &str = "ask_bot";
const NOT_THEIRS: &str = "You have no such request";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_works_until_the_person_removes_the_agent() {
        let db = Db::in_memory();
        let token = add(&db, " Claude  Code ", READ, &["b1".into()]).unwrap();
        assert!(add(&db, "Claude Code", ASK, &[]).is_err() && add(&db, "x", "all", &[]).is_err());
        let found = by_token(&db, &token).unwrap().unwrap();
        assert_eq!((found.name.as_str(), found.bots.len(), tools(&found).len()), ("Claude Code", 1, 2));
        change(&db, found.id, ASK, &[], false).unwrap();
        assert!(by_token(&db, &token).unwrap().is_none());
        change(&db, found.id, ASK, &[], true).unwrap();
        let found = by_token(&db, &token).unwrap().unwrap();
        assert!(found.bots.is_empty() && found.used > 0 && tools(&found).len() == 3);
        let held: String = db.conn().query_row("SELECT token FROM outside_agents", [], |row| row.get(0)).unwrap();
        assert_ne!(held, token);
        remove(&db, found.id).unwrap();
        assert!(by_token(&db, &token).unwrap().is_none() && by_token(&db, "").unwrap().is_none());
        assert!(change(&db, found.id, ASK, &[], true).is_err());
    }

    #[test]
    fn a_turn_shows_the_name_of_its_agent_and_keeps_the_id() {
        let db = Db::in_memory();
        let turn = history::add(&db, "b1", "b1", "outside:3:Claude Code", "hi", "queued").unwrap();
        assert_eq!(history::origin(&db, turn).unwrap(), "outside:3:Claude Code");
        assert_eq!(history::turn(&db, turn).unwrap().1.origin, "outside:Claude Code");
        for same in ["user", "bot:b1", "outside:Claude Code", "outside:a:b"] {
            assert_eq!(shown(same.into()), same);
        }
    }

    #[test]
    fn an_agent_that_asks_too_much_waits() {
        let limits = Limits::default();
        for _ in 0..ASKS_AN_HOUR {
            limits.count(1, true).unwrap();
        }
        assert!(limits.count(1, true).is_err());
        assert!(limits.count(2, true).is_ok() && limits.count(1, false).is_ok());
    }
}
