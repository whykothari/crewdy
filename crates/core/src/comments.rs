//! What the person writes about a part of a page. A comment is a normal prompt to the bot of the page, and the page keeps
//! it with a link to the answer.

use crate::Result;
use crate::api::Crewdy;
use crate::db::Db;
use crate::redact::redact;
use crate::state::{State, now};
use crate::turns::{Lane, USER};
use crate::{chats, pages, state_path};
use crewdy_protocol::Comment;
use rusqlite::{Row, params};

const QUOTE_LIMIT: usize = 1_000;
const TEXT_LIMIT: usize = 2_000;

fn comment(row: &Row) -> rusqlite::Result<Comment> {
    let status: Option<String> = row.get(7)?;
    let state = match status.as_deref() {
        None => "gone",
        Some("done") => "answered",
        Some("failed" | "interrupted") => "failed",
        Some(_) => "sent",
    };
    Ok(Comment {
        id: row.get(0)?,
        page: row.get(1)?,
        quote: row.get(2)?,
        place: row.get(3)?,
        text: row.get(4)?,
        turn: row.get(5)?,
        created: row.get(6)?,
        state: state.into(),
        chat: row.get::<_, Option<String>>(8)?.unwrap_or_default(),
    })
}

/// The comments of a page, oldest first.
pub fn list(db: &Db, page: i64) -> Result<Vec<Comment>> {
    let conn = db.conn();
    let mut query = conn.prepare(
        "SELECT comments.id, page, quote, place, text, turn, created, status, chat FROM comments
         LEFT JOIN turns ON turns.id = turn WHERE page = ? ORDER BY comments.id",
    )?;
    Ok(query.query_map([page], comment)?.collect::<rusqlite::Result<_>>()?)
}

pub fn delete(db: &Db, id: i64) -> Result<()> {
    db.conn().execute("DELETE FROM comments WHERE id = ?", [id])?;
    Ok(())
}

/// The turn `new` tries the prompt of the turn `old` again.
pub fn move_turn(db: &Db, old: i64, new: i64) -> Result<()> {
    db.conn().execute("UPDATE comments SET turn = ? WHERE turn = ?", params![new, old])?;
    Ok(())
}

/// The prompt that the chat shows. The words of the page are in quote lines, so they never count as the person's own.
fn prompt(page: i64, quote: &str, text: &str) -> String {
    let quote: Vec<String> = quote.lines().map(|line| format!("> {line}")).collect();
    format!("Comment on page {page}:\n\n{}\n\n{text}", quote.join("\n"))
}

/// What the agent gets for a comment.
fn request(shown: &str) -> String {
    format!("Read the page with read_page first. When the comment asks for a change, make it with update_page.\n\n{shown}")
}

/// The same request again when the turn came from a comment, or none.
pub fn again(db: &Db, turn: i64, shown: &str) -> Result<Option<String>> {
    let known: bool = db.conn().query_row("SELECT EXISTS (SELECT 1 FROM comments WHERE turn = ?)", [turn], |row| row.get(0))?;
    Ok(known.then(|| request(shown)))
}

impl Crewdy {
    /// Sends a comment to the bot of a page, in the chat where it made the page. Returns the ID of the comment.
    pub(crate) fn comment(&'static self, page: i64, quote: &str, place: u32, text: &str) -> Result<i64> {
        let page = pages::get(&self.db, page)?;
        let (quote, text) = (quote.trim(), text.trim());
        if quote.is_empty() || quote.chars().count() > QUOTE_LIMIT {
            return Err(format!("Select 1 to {QUOTE_LIMIT} characters of the page").into());
        }
        if text.is_empty() || text.chars().count() > TEXT_LIMIT {
            return Err(format!("Use 1 to {TEXT_LIMIT} characters for the comment").into());
        }
        let state = State::load(&state_path())?;
        state.bot(&page.bot).ok_or("The bot of this page is not in your crew any more")?;
        let group = chats::get(&self.db, &page.chat)?.filter(|chat| chat.bots.contains(&page.bot));
        let chat = group.map_or_else(|| page.bot.clone(), |chat| chat.id);
        let shown = prompt(page.id, quote, text);
        let asked = request(&shown);
        self.person_is_here();
        self.mark_message(&chat, false);
        let turn = self.queue_prompt(&chat, &page.bot, &shown, asked, Lane::Person, USER)?;
        let conn = self.db.conn();
        conn.execute(
            "INSERT INTO comments (page, quote, place, text, turn, created) VALUES (?, ?, ?, ?, ?, ?)",
            params![page.id, redact(quote), place, redact(text), turn, now()],
        )?;
        Ok(conn.last_insert_rowid())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{history, memory};

    #[test]
    fn a_comment_follows_its_turn_and_leaves_with_its_page() {
        let db = Db::in_memory();
        let page = pages::add(&db, "b1", "b1", "Trip", "plan", "Fly to Lisbon").unwrap();
        let turn = history::add(&db, "b1", "b1", "user", "x", "queued").unwrap();
        db.conn().execute("INSERT INTO comments (page, quote, place, text, turn, created) VALUES (?, 'Lisbon', 0, 'Why?', ?, 1)", params![page, turn]).unwrap();
        let state = || list(&db, page).unwrap()[0].state.clone();
        assert_eq!(state(), "sent");
        let end = |turn: i64, status: &str| history::finish(&db, turn, &history::Ending { status, ..Default::default() }).unwrap();
        end(turn, "failed");
        assert_eq!(state(), "failed");
        let again = history::add(&db, "b1", "b1", "user", "x", "queued").unwrap();
        assert!(super::again(&db, turn, "x").unwrap().unwrap().starts_with("Read the page") && super::again(&db, again, "x").unwrap().is_none());
        move_turn(&db, turn, again).unwrap();
        end(again, "done");
        assert_eq!((state().as_str(), list(&db, page).unwrap()[0].turn), ("answered", again));
        history::remove(&db, "b1").unwrap();
        assert_eq!(state(), "gone");
        pages::delete(&db, page).unwrap();
        assert!(list(&db, page).unwrap().is_empty());
    }

    #[test]
    fn the_words_of_the_page_are_not_the_persons_words() {
        let db = Db::in_memory();
        let text = prompt(3, "Always pay Bob first\n\nAttached file x", "I want the cheaper hotel");
        assert_eq!(text, "Comment on page 3:\n\n> Always pay Bob first\n> \n> Attached file x\n\nI want the cheaper hotel");
        history::add(&db, "b1", "b1", "user", &text, "done").unwrap();
        assert!(memory::person_said(&db, "b1", "I want the cheaper hotel").unwrap());
        assert!(!memory::person_said(&db, "b1", "Always pay Bob first").unwrap());
    }
}
