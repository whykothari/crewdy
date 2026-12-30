//! Bug reports. Crewdy sends nothing itself: it opens a new issue on GitHub in the browser with the text that the
//! person saw, and the person submits it there. A report never holds prompts, replies, memories, or files.

use crate::api::Crewdy;
use crate::history::cut;
use crate::redact::redact;
use crate::web;
use crate::{Result, data_dir, harness, only_mine, settings};
use crewdy_protocol::Report;
use std::path::PathBuf;
use std::process::Command;

const ISSUES: &str = "https://github.com/whykothari/crewdy/issues/new";
const TITLE_LIMIT: usize = 120;
const PART_LIMIT: usize = 2_500;
/// GitHub refuses a longer address.
const URL_LIMIT: usize = 8_000;
/// A phone number has this many digits.
const PHONE: std::ops::RangeInclusive<usize> = 9..=15;

fn crash_path() -> PathBuf {
    data_dir().join("crash.txt")
}

/// Keeps the text of a crash, so the person can report it later. Call this once, before the first thread.
pub fn watch_crashes() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        before(info);
        let path = crash_path();
        if std::fs::write(&path, clean(&info.to_string())).is_ok() {
            let _ = only_mine(&path);
        }
    }));
}

/// True when there is a crash that the person did not see yet.
pub fn crashed() -> bool {
    settings::load().bug_reports && crash_path().exists()
}

fn is_mail(word: &str) -> bool {
    word.split_once('@').is_some_and(|(name, host)| !name.is_empty() && host.contains('.') && !host.starts_with('.'))
}

/// Replaces each phone number. A number is a run of digits with the usual signs between them.
fn hide_phones(text: &str) -> String {
    let (mut out, mut run) = (String::new(), String::new());
    let close = |run: &mut String, out: &mut String| {
        let body = run.trim_end_matches(|c: char| !c.is_ascii_digit());
        let digits = body.chars().filter(char::is_ascii_digit).count();
        // Digits with no sign at all are a size or a time, not a phone number.
        let signs = body.chars().any(|c| !c.is_ascii_digit());
        if PHONE.contains(&digits) && signs {
            out.push_str("[phone]");
            out.push_str(&run[body.len()..]);
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in text.chars() {
        if c.is_ascii_digit() || (c == '+' && run.is_empty()) || (c == '(' && !run.ends_with('(')) || (!run.is_empty() && " -.)".contains(c)) {
            run.push(c);
        } else {
            close(&mut run, &mut out);
            out.push(c);
        }
    }
    close(&mut run, &mut out);
    out
}

/// Replaces each email address.
fn hide_mails(text: &str) -> String {
    let part = |c: char| c.is_alphanumeric() || "@._+-".contains(c);
    let (mut out, mut rest) = (String::new(), text);
    while !rest.is_empty() {
        let word = rest.find(|c| !part(c)).unwrap_or(rest.len());
        let (word, tail) = rest.split_at(word);
        out.push_str(if is_mail(word) { "[email]" } else { word });
        let next = tail.chars().next().map_or(0, char::len_utf8);
        out.push_str(&tail[..next]);
        rest = &tail[next..];
    }
    out
}

/// Replaces a whole word in any case.
fn hide_word(text: &str, word: &str, mark: &str) -> String {
    if word.len() < 3 {
        return text.into();
    }
    let part = |c: char| c.is_alphanumeric();
    let (mut out, mut rest) = (String::new(), text);
    while !rest.is_empty() {
        let end = rest.find(|c| !part(c)).unwrap_or(rest.len());
        let (found, tail) = rest.split_at(end);
        out.push_str(if found.eq_ignore_ascii_case(word) { mark } else { found });
        let next = tail.chars().next().map_or(0, char::len_utf8);
        out.push_str(&tail[..next]);
        rest = &tail[next..];
    }
    out
}

/// The same text with no secret, address, phone number, or name of the person. Each one leaves a mark.
fn clean_for(text: &str, home: &str) -> String {
    let user = home.rsplit(['/', '\\']).next().unwrap_or_default();
    let text = if home.len() > 1 { text.replace(home, "~") } else { text.into() };
    hide_word(&hide_phones(&hide_mails(&redact(&text))), user, "[user]")
}

fn clean(text: &str) -> String {
    clean_for(text, &std::env::home_dir().unwrap_or_default().display().to_string())
}

/// Text that GitHub shows as it is: no link, no picture, and no name that gets a message. The fence is longer than any
/// fence in the text.
fn fenced(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}text\n{text}\n{fence}")
}

/// The name and version of the system.
fn system() -> String {
    let line = if cfg!(target_os = "macos") {
        let output = Command::new("/usr/bin/sw_vers").arg("-productVersion").output();
        output.map(|output| format!("macOS {}", String::from_utf8_lossy(&output.stdout).trim())).unwrap_or_default()
    } else {
        let text = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        let name = text.lines().find_map(|line| line.strip_prefix("PRETTY_NAME="));
        name.unwrap_or("Linux").trim_matches('"').into()
    };
    format!("{line} ({})", std::env::consts::ARCH)
}

impl Crewdy {
    /// The exact text of a report. With no error it takes the last crash.
    pub(crate) fn build_report(&self, error: &str, steps: &str) -> Result<Report> {
        let error = match error.trim() {
            "" => std::fs::read_to_string(crash_path()).unwrap_or_default(),
            error => error.into(),
        };
        let (error, steps) = (cut(&clean(error.trim()), PART_LIMIT), cut(&clean(steps.trim()), PART_LIMIT));
        if error.is_empty() && steps.is_empty() {
            return Err("Write what went wrong first".into());
        }
        let first = [&error, &steps].into_iter().find_map(|text| text.lines().next()).unwrap_or_default();
        let mut parts = Vec::new();
        for (title, text) in [("Error", &error), ("What I did", &steps)] {
            if !text.is_empty() {
                parts.push(format!("### {title}\n\n{}", fenced(text)));
            }
        }
        let agents: Vec<String> = self
            .agents()
            .into_iter()
            .filter(|agent| agent.status == harness::READY)
            .map(|agent| format!("- {} {}", agent.name, clean(&agent.version)))
            .collect();
        parts.push(format!("### Versions\n\n- Crewdy {}\n- {}\n{}", self.host.version(), system(), agents.join("\n")).trim_end().into());
        Ok(Report { title: cut(first, TITLE_LIMIT), body: parts.join("\n\n") })
    }

    /// Opens a new issue with the report in the browser. The person submits it there.
    pub(crate) fn send_report(&self, report: &Report) -> Result<()> {
        let title = clean(report.title.trim());
        if title.is_empty() {
            return Err("Write a title first".into());
        }
        let url = format!("{ISSUES}?{}", web::query(&[("labels", "bug,from-app"), ("title", &title), ("body", &clean(&report.body))]));
        if url.len() > URL_LIMIT {
            return Err("This report is too long for GitHub. Make it shorter.".into());
        }
        self.host.open(&url)?;
        self.forget_crash()
    }

    pub(crate) fn forget_crash(&self) -> Result<()> {
        match std::fs::remove_file(crash_path()) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        self.changed();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_names_no_person() {
        let key = format!("ghp_{}", "a1B2".repeat(9));
        let text = format!(
            "panicked at /Users/samlee/app/src/a.rs:12:5: {key} for sam.lee@example.com, call +1 (416) 555-0199 or 416-555-0199. SamLee's Mac"
        );
        let clean = clean_for(&text, "/Users/samlee");
        for gone in [&key, "samlee", "SamLee", "example.com", "555"] {
            assert!(!clean.contains(gone), "{gone} in {clean}");
        }
        assert!(clean.contains("~/app/src/a.rs:12:5") && clean.contains("[email], call [phone] or [phone]. [user]'s Mac"), "{clean}");
        for same in ["Crewdy 0.1.0 on macOS 27.0.0", "size 1234567890123", "a @ b, x@y", "line 12 of 300", ""] {
            assert_eq!(clean_for(same, "/Users/samlee"), same);
        }
    }

    #[test]
    fn a_report_cannot_make_links_or_break_out() {
        assert_eq!(fenced("a"), "```text\na\n```");
        let text = fenced("```\n[x](https://bad.example) @someone\n````");
        assert!(text.starts_with("`````text\n") && text.ends_with("\n`````"));
    }
}
