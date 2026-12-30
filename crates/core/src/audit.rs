//! The activity log: what each bot did, and who approved it. Crewdy writes it, never the bot. A decision and its
//! result are two rows. Rows only go away by age.

use crate::Result;
use crate::db::Db;
use crate::history::cut;
use crate::redact::redact;
use crate::state::now;
use crewdy_protocol::AuditRow;
use rusqlite::{Row, params};

const PAGE: usize = 100;
const TEXT_LIMIT: usize = 500;
const COLUMNS: &str = "id, time, bot, tool, kind, input, result, who";

/// One event. The bot is its ID.
pub struct Event<'a> {
    pub bot: &'a str,
    pub tool: &'a str,
    /// "decision" or "result".
    pub kind: &'a str,
    pub input: &'a str,
    pub result: &'a str,
    pub who: &'a str,
}

pub fn write(db: &Db, event: &Event) -> Result<()> {
    db.conn().execute(
        "INSERT INTO audit (time, bot, tool, kind, input, result, who) VALUES (?, ?, ?, ?, ?, ?, ?)",
        params![
            now(),
            event.bot,
            event.tool,
            event.kind,
            cut(&redact(event.input), TEXT_LIMIT),
            cut(&redact(event.result), TEXT_LIMIT),
            event.who
        ],
    )?;
    Ok(())
}

fn audit_row(row: &Row) -> rusqlite::Result<AuditRow> {
    Ok(AuditRow {
        id: row.get(0)?,
        time: row.get(1)?,
        bot: row.get(2)?,
        tool: row.get(3)?,
        kind: row.get(4)?,
        input: row.get(5)?,
        result: row.get(6)?,
        who: row.get(7)?,
    })
}

/// Newest rows first, before the row `before`.
pub fn page(db: &Db, bot: Option<&str>, tool: Option<&str>, before: Option<i64>) -> Result<Vec<AuditRow>> {
    let conn = db.conn();
    let mut query = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM audit WHERE (?1 IS NULL OR bot = ?1) AND (?2 IS NULL OR tool = ?2) AND id < ?3
         ORDER BY id DESC LIMIT {PAGE}"
    ))?;
    let rows = query.query_map(params![bot, tool, before.unwrap_or(i64::MAX)], audit_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn prune(db: &Db, days: u32) -> Result<()> {
    let cutoff = now().saturating_sub(u64::from(days) * 24 * 60 * 60);
    db.conn().execute("DELETE FROM audit WHERE time < ?", [cutoff])?;
    Ok(())
}

/// A field that a spreadsheet reads as text. A leading `=` or `+` would run as a formula.
fn field(text: &str) -> String {
    let safe = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{text}") } else { text.into() };
    format!("\"{}\"", safe.replace('"', "\"\""))
}

/// The whole log, oldest row first. `name` gives the name of a bot by its ID.
pub fn csv(db: &Db, name: impl Fn(&str) -> String) -> Result<String> {
    let conn = db.conn();
    let mut query = conn.prepare(&format!("SELECT {COLUMNS} FROM audit ORDER BY id"))?;
    let mut out = String::from("unix_time,bot,tool,kind,input,result,who\n");
    for row in query.query_map([], audit_row)? {
        let row = row?;
        let fields = [&name(&row.bot), &row.tool, &row.kind, &row.input, &row.result, &row.who].map(|text| field(text));
        out.push_str(&format!("{},{}\n", row.time, fields.join(",")));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event<'a>(bot: &'a str, input: &'a str) -> Event<'a> {
        Event { bot, tool: "Shell", kind: "decision", input, result: "allowed", who: "you" }
    }

    #[test]
    fn rows_filter_and_never_change() {
        let db = Db::in_memory();
        write(&db, &event("b1", "ls")).unwrap();
        write(&db, &event("b2", "export TOKEN=hunter2hunter2")).unwrap();
        assert_eq!(page(&db, Some("b1"), None, None).unwrap().len(), 1);
        let all = page(&db, None, Some("Shell"), None).unwrap();
        assert_eq!((all.len(), all[0].bot.as_str()), (2, "b2"));
        assert!(!all[0].input.contains("hunter2"));
        assert_eq!(page(&db, None, None, Some(all[0].id)).unwrap().len(), 1);
        assert!(db.conn().execute("UPDATE audit SET who = 'x'", []).is_err());
    }

    #[test]
    fn the_csv_quotes_text_and_stops_formulas() {
        let db = Db::in_memory();
        write(&db, &event("b1", "=HYPERLINK(\"x\")")).unwrap();
        let csv = csv(&db, |_| "Nova".into()).unwrap();
        assert!(csv.lines().nth(1).unwrap().contains(r#""Nova","Shell","decision","'=HYPERLINK(""x"")""#), "{csv}");
    }
}
