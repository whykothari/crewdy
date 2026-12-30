//! Pages: Markdown that a bot or the person writes and keeps. Each save makes a new revision, and a save from an old
//! revision is refused, so an edit of the person and an edit of a bot do not overwrite each other.

use crate::Result;
use crate::db::Db;
use crate::redact::redact;
use crate::state::now;
use crewdy_protocol::Page;
use rusqlite::{Connection, OptionalExtension, Row, params};

const TITLE_LIMIT: usize = 120;
const BODY_LIMIT: usize = 200_000;
/// The first characters of a page in a list.
const PREVIEW: usize = 400;
const KINDS: [&str; 4] = ["doc", "plan", "brief", "dashboard"];
const KEEP_REVISIONS: i64 = 50;

fn page(row: &Row) -> rusqlite::Result<Page> {
    Ok(Page {
        id: row.get(0)?,
        bot: row.get(1)?,
        title: row.get(2)?,
        kind: row.get(3)?,
        body: row.get(4)?,
        revision: row.get(5)?,
        updated: row.get(6)?,
        chat: row.get(7)?,
    })
}

fn check(title: &str, kind: &str, body: &str) -> Result<()> {
    if title.trim().is_empty() || title.chars().count() > TITLE_LIMIT {
        return Err(format!("Use 1 to {TITLE_LIMIT} characters for the title").into());
    }
    if !KINDS.contains(&kind) {
        return Err("Use doc, plan, brief, or dashboard for the kind".into());
    }
    if body.len() > BODY_LIMIT {
        return Err("This page is too long".into());
    }
    Ok(())
}

pub fn add(db: &Db, bot: &str, chat: &str, title: &str, kind: &str, body: &str) -> Result<i64> {
    check(title, kind, body)?;
    let mut conn = db.conn();
    let all = conn.transaction()?;
    all.execute(
        "INSERT INTO pages (bot, chat, title, kind, body, revision, updated) VALUES (?, ?, ?, ?, ?, 1, ?)",
        params![bot, chat, title.trim(), kind, redact(body), now()],
    )?;
    let id = all.last_insert_rowid();
    keep_revision(&all, id)?;
    all.commit()?;
    Ok(id)
}

fn keep_revision(conn: &Connection, id: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO page_revisions (page, revision, title, body, time) SELECT id, revision, title, body, updated FROM pages WHERE id = ?",
        [id],
    )?;
    conn.execute(
        "DELETE FROM page_revisions WHERE page = ?1 AND revision <= (SELECT revision FROM pages WHERE id = ?1) - ?2",
        params![id, KEEP_REVISIONS],
    )?;
    Ok(())
}

/// Saves a change that started from `revision`. Returns the new revision.
pub fn save(db: &Db, id: i64, title: &str, body: &str, revision: i64) -> Result<i64> {
    let old = get(db, id)?;
    check(title, &old.kind, body)?;
    let mut conn = db.conn();
    let all = conn.transaction()?;
    let changed = all.execute(
        "UPDATE pages SET title = ?, body = ?, revision = revision + 1, updated = ? WHERE id = ? AND revision = ?",
        params![title.trim(), redact(body), now(), id, revision],
    )?;
    if changed == 0 {
        return Err(format!("This page changed after revision {revision}. Read it again, then make your change.").into());
    }
    keep_revision(&all, id)?;
    all.commit()?;
    Ok(revision + 1)
}

pub fn get(db: &Db, id: i64) -> Result<Page> {
    let sql = "SELECT id, bot, title, kind, body, revision, updated, chat FROM pages WHERE id = ?";
    Ok(db.conn().query_row(sql, [id], page).optional()?.ok_or("Crewdy has no such page")?)
}

/// The pages of one bot or of all bots, newest first, with only the start of each text.
pub fn list(db: &Db, bot: Option<&str>) -> Result<Vec<Page>> {
    let conn = db.conn();
    let mut query = conn.prepare(
        "SELECT id, bot, title, kind, substr(body, 1, ?2), revision, updated, chat FROM pages
         WHERE ?1 IS NULL OR bot = ?1 ORDER BY updated DESC, id DESC",
    )?;
    Ok(query.query_map(params![bot, PREVIEW], page)?.collect::<rusqlite::Result<_>>()?)
}

/// The kept revisions of a page, newest first.
pub fn revisions(db: &Db, id: i64) -> Result<Vec<Page>> {
    let conn = db.conn();
    let mut query = conn.prepare(
        "SELECT pages.id, bot, page_revisions.title, kind, page_revisions.body, page_revisions.revision, time, chat
         FROM page_revisions JOIN pages ON pages.id = page WHERE page = ? ORDER BY page_revisions.revision DESC",
    )?;
    Ok(query.query_map([id], page)?.collect::<rusqlite::Result<_>>()?)
}

/// The pages of a deleted bot stay in the library, because the person can still need them.
pub fn keep_of(db: &Db, bot: &str) -> Result<()> {
    db.conn().execute("UPDATE pages SET bot = '' WHERE bot = ?", [bot])?;
    Ok(())
}

pub fn delete(db: &Db, id: i64) -> Result<()> {
    db.conn().execute("DELETE FROM pages WHERE id = ?", [id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_edits_from_one_revision_do_not_overwrite_each_other() {
        let db = Db::in_memory();
        let id = add(&db, "b1", "c1", "Trip", "plan", "# May").unwrap();
        assert_eq!(save(&db, id, "Trip", "# May\nFly", 1).unwrap(), 2);
        assert!(save(&db, id, "Trip", "# June", 1).unwrap_err().to_string().contains("changed"));
        assert_eq!(get(&db, id).unwrap().body, "# May\nFly");
        assert_eq!(revisions(&db, id).unwrap().iter().map(|page| page.revision).collect::<Vec<_>>(), [2, 1]);
        assert!(add(&db, "b1", "c1", "Trip", "html", "x").is_err());
        assert!(list(&db, Some("b2")).unwrap().is_empty());
        delete(&db, id).unwrap();
        assert!(revisions(&db, id).unwrap().is_empty() && list(&db, None).unwrap().is_empty());
    }
}
