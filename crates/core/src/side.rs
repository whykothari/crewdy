//! Side chats: a short question beside the main chat of a bot or a group. A side chat knows the main chat so far, and
//! nothing of it goes back there. Its turns run in a place of their own, so the bot can answer while it works.
//!
//! The ID of a side chat is the ID of its main chat, a mark, and a part of its own. So it goes with its main chat, and it
//! needs no table: its turns say when it started, and its first question is its title.

use crate::Result;
use crate::db::Db;
use crate::history;
use crewdy_protocol::{Exchange, SideChat};
use rusqlite::params;

const MARK: &str = "~side~";
/// Who asked in a side chat. The memories come only from the origin "user", so nothing here goes in them.
pub const ORIGIN: &str = "side";
const TITLE_LIMIT: usize = 80;
/// The tools of Crewdy that a bot has in a side chat, besides those of its apps. None of them changes something.
const TOOLS: [&str; 3] = ["recall", "read_page", "list_pages"];
pub const ABOUT: &str = "\
You are in a side chat. The person asks a short question beside the main chat, and you can be at work there at the same \
time in the same folder. Answer the question, and do not go on with the work of the main chat. Change no files here, and \
start no work that takes long. When the person wants a change, tell them to ask for it in the main chat.";

/// A new side chat of a chat.
pub fn new_id(chat: &str) -> Result<String> {
    Ok(format!("{chat}{MARK}{}", &crate::new_token()?[..10]))
}

/// The main chat of a side chat, or none for each other chat.
pub fn main_of(chat: &str) -> Option<&str> {
    chat.split_once(MARK).map(|(main, _)| main)
}

/// True for the chat itself and for each side chat of it.
pub fn is_in(chat: &str, main: &str) -> bool {
    chat == main || main_of(chat) == Some(main)
}

pub fn has_tool(name: &str) -> bool {
    TOOLS.contains(&name)
}

/// The side chats of a chat, the newest first.
pub fn list(db: &Db, main: &str) -> Result<Vec<SideChat>> {
    let conn = db.conn();
    let mut query = conn.prepare(
        "SELECT chat, prompt, time, (SELECT count(*) FROM turns AS all_of WHERE all_of.chat = turns.chat) FROM turns
         WHERE id IN (SELECT min(id) FROM turns WHERE substr(chat, 1, length(?1)) = ?1 GROUP BY chat) ORDER BY id DESC",
    )?;
    let rows = query.query_map([format!("{main}{MARK}")], |row| {
        let title: String = row.get(1)?;
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(TITLE_LIMIT).collect();
        Ok(SideChat { id: row.get(0)?, title, time: row.get(2)?, turns: row.get(3)? })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The turns of the main chat that a side chat does not know: those after the turn `seen`, and those that ended after it.
pub fn news(db: &Db, main: &str, seen: i64, turn: i64) -> Result<Vec<Exchange>> {
    let ids: Vec<i64> = {
        let conn = db.conn();
        let mut query = conn.prepare(
            "SELECT id FROM turns WHERE chat = ?1 AND id < ?3 AND status NOT IN ('note', 'quiet')
             AND (id > ?2 OR answered = 0 OR answered >= (SELECT time FROM turns WHERE id = ?2)) ORDER BY id",
        )?;
        query.query_map(params![main, seen, turn], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?
    };
    ids.into_iter().map(|id| Ok(history::turn(db, id)?.1)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::Ending;

    #[test]
    fn a_side_chat_belongs_to_its_main_chat() {
        let id = new_id("bot-1").unwrap();
        assert_eq!((main_of(&id), main_of("bot-1")), (Some("bot-1"), None));
        assert!(is_in(&id, "bot-1") && is_in("bot-1", "bot-1") && !is_in(&id, "bot-") && !is_in("bot-1", &id));
        assert_ne!(id, new_id("bot-1").unwrap());
        assert!(has_tool("recall") && !["create_routine", "create_task", "notify_user", "browser_open", "remember", "ask_bot"].into_iter().any(has_tool));
    }

    #[test]
    fn the_list_has_the_first_question_and_goes_with_the_main_chat() {
        let db = Db::in_memory();
        let (one, two) = (new_id("b1").unwrap(), new_id("b1").unwrap());
        history::add(&db, "b1", "b1", "user", "Plan my trip", "done").unwrap();
        history::add(&db, &one, "b1", ORIGIN, "What is\n a visa?", "done").unwrap();
        history::add(&db, &one, "b1", ORIGIN, "And then?", "done").unwrap();
        history::add(&db, &two, "b1", ORIGIN, "Second", "done").unwrap();
        history::add(&db, &new_id("b10").unwrap(), "b10", ORIGIN, "Other", "done").unwrap();
        let shown: Vec<(String, i64)> = list(&db, "b1").unwrap().into_iter().map(|side| (side.title, side.turns)).collect();
        assert_eq!(shown, [("Second".into(), 1), ("What is a visa?".into(), 2)]);
        history::remove(&db, &one).unwrap();
        assert_eq!(list(&db, "b1").unwrap().len(), 1);
        assert!(!history::last_of_each(&db).unwrap().contains_key(&two));
        history::remove(&db, "b1").unwrap();
        assert!(list(&db, "b1").unwrap().is_empty() && list(&db, "b10").unwrap().len() == 1);
    }

    #[test]
    fn a_side_chat_hears_again_about_a_turn_that_was_open() {
        let db = Db::in_memory();
        let open = history::add(&db, "b1", "b1", "user", "Slow work", "working").unwrap();
        let old = history::add(&db, "b1", "b1", "user", "Old", "done").unwrap();
        db.conn().execute("UPDATE turns SET answered = 1, time = 1 WHERE id = ?", [old]).unwrap();
        let asked = history::add(&db, "b1~side~x", "b1", ORIGIN, "What do you do?", "done").unwrap();
        let prompts = |seen: i64, turn: i64| news(&db, "b1", seen, turn).unwrap().into_iter().map(|turn| turn.prompt).collect::<Vec<_>>();
        assert_eq!(prompts(0, asked), ["Slow work", "Old"]);
        history::finish(&db, open, &Ending { answer: "Ready", status: "done", ..Ending::default() }).unwrap();
        assert_eq!(prompts(asked, asked + 1), ["Slow work"]);
    }
}
