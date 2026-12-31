//! Reads a schedule line with the 5 cron fields: minute, hour, day of the month, month, and day of the week, in local
//! time. SQLite turns local time into seconds, so a change to summer time needs no code here.

use crate::Result;
use crate::db::Db;
use rusqlite::{OptionalExtension, params};

/// A date that comes only in a leap year still has its next time in this many days.
const DAYS_AHEAD: u32 = 4 * 366;
const DAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
/// The Unix time of a local time such as "2027-01-02 09:30". A time that summer time skips, and a date that is not in the
/// calendar, read back as another time, so they give no row.
const SECONDS: &str = "SELECT CAST(strftime('%s', ?1, 'utc') AS INTEGER) WHERE strftime('%Y-%m-%d %H:%M', ?1, 'utc', 'localtime') = ?1";
const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

#[derive(Debug, PartialEq)]
pub struct Schedule {
    minutes: Vec<u32>,
    hours: Vec<u32>,
    days: Vec<u32>,
    months: Vec<u32>,
    weekdays: Vec<u32>,
    /// Cron runs on a day that matches either day field, when both have a limit.
    either_day: bool,
}

/// A number, or a name such as "mon" at its place in `names`, counted from `first`.
fn value(text: &str, names: &[&str], first: u32) -> Result<u32> {
    if let Some(at) = names.iter().position(|name| text.eq_ignore_ascii_case(name)) {
        return Ok(at as u32 + first);
    }
    text.parse().map_err(|_| format!("\"{text}\" is not a time in a schedule").into())
}

fn field(text: &str, min: u32, max: u32, names: &[&str]) -> Result<Vec<u32>> {
    let mut values = Vec::new();
    for part in text.split(',') {
        let (range, step) = part.split_once('/').map_or((part, None), |(range, step)| (range, Some(step)));
        let step: u32 = step.map_or(Ok(1), str::parse).map_err(|_| format!("\"{part}\" has a bad step"))?;
        let (from, to) = match range.split_once('-') {
            _ if range == "*" => (min, max),
            Some((from, to)) => (value(from, names, min)?, value(to, names, min)?),
            None => {
                let from = value(range, names, min)?;
                (from, if part.contains('/') { max } else { from })
            }
        };
        if from < min || to > max || from > to || step == 0 {
            return Err(format!("\"{part}\" is outside {min} to {max}").into());
        }
        values.extend((from..=to).step_by(step as usize));
    }
    values.sort_unstable();
    values.dedup();
    Ok(values)
}

impl Schedule {
    pub fn parse(line: &str) -> Result<Self> {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [minutes, hours, days, months, weekdays] = fields.as_slice() else {
            return Err("A schedule has 5 fields: minute, hour, day, month, weekday. For example: 0 8 * * mon-fri".into());
        };
        // 7 is Sunday too.
        let mut week = field(weekdays, 0, 7, &DAYS)?;
        week.iter_mut().for_each(|day| *day %= 7);
        Ok(Self {
            minutes: field(minutes, 0, 59, &[])?,
            hours: field(hours, 0, 23, &[])?,
            days: field(days, 1, 31, &[])?,
            months: field(months, 1, 12, &MONTHS)?,
            weekdays: week,
            either_day: !days.starts_with('*') && !weekdays.starts_with('*'),
        })
    }

    fn runs_on(&self, day: u32, month: u32, weekday: u32) -> bool {
        let (day, weekday) = (self.days.contains(&day), self.weekdays.contains(&weekday));
        self.months.contains(&month) && if self.either_day { day || weekday } else { day && weekday }
    }

    /// The first time after `after`, in Unix seconds.
    pub fn next(&self, db: &Db, after: u64) -> Result<u64> {
        let conn = db.conn();
        let mut day_of = conn.prepare(
            "SELECT strftime('%Y-%m-%d', d), CAST(strftime('%d', d) AS INTEGER), CAST(strftime('%m', d) AS INTEGER),
             CAST(strftime('%w', d) AS INTEGER) FROM (SELECT date(?1, 'unixepoch', 'localtime', '+' || ?2 || ' days') AS d)",
        )?;
        let mut seconds = conn.prepare(SECONDS)?;
        for ahead in 0..DAYS_AHEAD {
            let (date, day, month, weekday): (String, u32, u32, u32) =
                day_of.query_row(params![after, ahead], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?;
            if !self.runs_on(day, month, weekday) {
                continue;
            }
            for hour in &self.hours {
                for minute in &self.minutes {
                    let local = format!("{date} {hour:02}:{minute:02}");
                    let found = seconds.query_map([&local], |row| row.get::<_, u64>(0))?.next().transpose()?;
                    if let Some(time) = found.filter(|time| *time > after) {
                        return Ok(time);
                    }
                }
            }
        }
        Err("This schedule never runs".into())
    }
}

/// The Unix time of one local date and time, such as "2027-01-02 09:30".
pub fn date(db: &Db, local: &str) -> Result<u64> {
    let local = local.trim();
    let conn = db.conn();
    if let Some(time) = conn.query_row(SECONDS, [local], |row| row.get(0)).optional()? {
        return Ok(time);
    }
    // The calendar has this time, but the clocks of this place do not.
    let skipped = conn.query_row("SELECT strftime('%Y-%m-%d %H:%M', ?1) IS ?1", [local], |row| row.get(0))?;
    Err(if skipped {
        format!("{local} does not come, because the clocks go forward then. Choose an earlier or a later time.")
    } else {
        format!("\"{local}\" is not a date and a time. Use a form like 2027-01-02 09:30.")
    }
    .into())
}

/// The local time now, with the day of the week, such as "wed 2026-12-30 14:32".
pub fn clock(db: &Db) -> Result<String> {
    let (day, time): (usize, String) = db.conn().query_row(
        "SELECT CAST(strftime('%w', 'now', 'localtime') AS INTEGER), strftime('%Y-%m-%d %H:%M', 'now', 'localtime')",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(format!("{} {time}", DAYS[day]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(db: &Db, line: &str, local: &str) -> String {
        let start: u64 = db.conn().query_row("SELECT CAST(strftime('%s', ?, 'utc') AS INTEGER)", [local], |row| row.get(0)).unwrap();
        let time = Schedule::parse(line).unwrap().next(db, start).unwrap();
        db.conn().query_row("SELECT strftime('%Y-%m-%d %H:%M', ?, 'unixepoch', 'localtime')", [time], |row| row.get(0)).unwrap()
    }

    #[test]
    fn the_next_time_is_right() {
        let db = Db::in_memory();
        // 2026-12-30 is a Wednesday.
        for (line, expected) in [
            ("0 8 * * *", "2026-12-31 08:00"),
            ("30 9 * * *", "2026-12-30 09:30"),
            ("0 8 * * mon-fri", "2026-12-31 08:00"),
            ("0 8 * * sun", "2027-01-03 08:00"),
            ("0 8 * * 7", "2027-01-03 08:00"),
            ("*/15 * * * *", "2026-12-30 09:15"),
            ("0 8 1 * *", "2027-01-01 08:00"),
            ("0 8 15 * mon", "2027-01-04 08:00"),
            ("0 0 29 feb *", "2028-02-29 00:00"),
            ("5,10 9-10 * * *", "2026-12-30 09:05"),
        ] {
            assert_eq!(next(&db, line, "2026-12-30 09:00"), expected, "{line}");
        }
    }

    #[test]
    fn a_date_is_one_real_moment() {
        let db = Db::in_memory();
        let time = date(&db, " 2027-01-02 09:30 ").unwrap();
        let back: String = db.conn().query_row("SELECT strftime('%Y-%m-%d %H:%M', ?, 'unixepoch', 'localtime')", [time], |row| row.get(0)).unwrap();
        assert_eq!(back, "2027-01-02 09:30");
        for bad in ["", "soon", "now", "2027-02-30 09:30", "2027-01-02", "2027-01-02 25:00", "09:30", "2027-1-2 9:30"] {
            assert!(date(&db, bad).is_err(), "{bad}");
        }
        assert!(date(&db, &clock(&db).unwrap()[4..]).unwrap() <= crate::state::now());
    }

    #[test]
    fn a_bad_line_says_what_is_wrong() {
        for line in ["", "0 8 * *", "61 8 * * *", "0 8 * * funday", "0 8-6 * * *", "*/0 * * * *", "0 8 0 * *"] {
            assert!(Schedule::parse(line).is_err(), "{line}");
        }
        let never = Schedule::parse("0 0 31 feb *").unwrap();
        assert!(never.next(&Db::in_memory(), 0).is_err());
    }
}
