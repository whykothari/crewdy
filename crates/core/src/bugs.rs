//! Bug reports. Crewdy sends nothing itself: it opens a new issue on GitHub in the browser with the text that the
//! person saw, and the person submits it there. A report never holds prompts, replies, memories, or files.

use crate::api::Crewdy;
use crate::history::cut;
use crate::redact::redact;
use crate::web;
use crate::{Result, data_dir, harness, only_mine, personal, settings};
use crewdy_protocol::Report;
use std::path::PathBuf;
use std::process::Command;

const ISSUES: &str = "https://github.com/whykothari/crewdy/issues/new";
const TITLE_LIMIT: usize = 120;
const PART_LIMIT: usize = 2_500;
/// GitHub refuses a longer address.
const URL_LIMIT: usize = 8_000;
/// Messages of Rust itself. After these starts comes the value that was wrong.
const WHOLE_STARTS: [&str; 3] =
    ["called `Result::unwrap()` on an `Err` value", "assertion `left == right` failed", "assertion `left != right` failed"];
/// These say which numbers were wrong, and can then quote the text.
const CUT_STARTS: [&str; 8] = [
    "index out of bounds", "byte index", "start byte index", "end byte index", "range start index", "range end index", "slice index starts at",
    "begin <= end",
];

fn crash_path() -> PathBuf {
    data_dir().join("crash.txt")
}

/// Keeps the text of a crash, so the person can report it later. Call this once, before the first thread.
pub fn watch_crashes() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        before(info);
        let path = crash_path();
        let message = info.payload().downcast_ref::<String>().map_or("", String::as_str);
        let message = safe_message(info.payload().downcast_ref::<&str>().copied(), message);
        let place = info.location().map(ToString::to_string).unwrap_or_default();
        if std::fs::write(&path, clean(&format!("panicked at {place}:\n{message}"))).is_ok() {
            let _ = only_mine(&path);
        }
    }));
}

/// True when there is a crash that the person did not see yet.
pub fn crashed() -> bool {
    settings::load().bug_reports && crash_path().exists()
}

/// What a panic says, when it cannot hold words of a chat. A fixed text of the program is safe. The text of an error or of
/// a slice is not, so of a known message only the start stays, up to the first mark.
fn safe_message(fixed: Option<&str>, message: &str) -> String {
    if let Some(fixed) = fixed {
        return fixed.into();
    }
    if let Some(whole) = WHOLE_STARTS.iter().find(|start| message.starts_with(*start)) {
        return (*whole).into();
    }
    let known = CUT_STARTS.iter().any(|start| message.starts_with(start));
    let end = message.find(['`', '\'', '"', '\n']).unwrap_or(message.len());
    if known { message[..end].trim().into() } else { "The message can hold private text, so it is not here.".into() }
}

/// The same text with no secret, address, phone number, or name of the person. Each one leaves a mark.
fn clean_for(text: &str, home: &str) -> String {
    personal::hide(&redact(text), home, |_, _, _| true)
}

fn clean(text: &str) -> String {
    clean_for(text, &personal::home())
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
    use std::hint::black_box;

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
        assert!(clean.contains("~/app/src/a.rs:12:5") && clean.contains("[email], call [phone] or [phone]. [name]'s Mac"), "{clean}");
        for same in ["Crewdy 0.1.0 on macOS 27.0.0", "size 1234567890123", "a @ b, x@y", "line 12 of 300", ""] {
            assert_eq!(clean_for(same, "/Users/samlee"), same);
        }
    }

    #[test]
    fn a_crash_says_nothing_of_a_chat() {
        let crash = |run: fn()| {
            let error = std::panic::catch_unwind(run).unwrap_err();
            safe_message(error.downcast_ref::<&str>().copied(), error.downcast_ref::<String>().map_or("", String::as_str))
        };
        // The compiler cannot see through these, so it does not reject a line that always fails.
        fn text() -> String {
            black_box("my secret é").into()
        }
        assert_eq!(crash(|| drop(text()[..11].to_string())), "end byte index 11 is not a char boundary; it is inside");
        assert!(!crash(|| drop(text()[..99].to_string())).contains("secret"));
        assert!(!crash(|| assert_eq!(text(), "x")).contains("secret"));
        assert!(!crash(|| panic!("{}", text())).contains("secret"));
        assert_eq!(crash(|| black_box(Err::<(), _>(text())).unwrap()), WHOLE_STARTS[0]);
        assert!(!crash(|| black_box(Err::<(), _>(text())).expect("reads")).contains("secret"));
        assert_eq!(crash(|| black_box(None::<()>).unwrap()), "called `Option::unwrap()` on a `None` value");
        assert_eq!(crash(|| drop(black_box(vec![text()])[black_box(3)].clone())), "index out of bounds: the len is 1 but the index is 3");
    }

    #[test]
    fn a_report_cannot_make_links_or_break_out() {
        assert_eq!(fenced("a"), "```text\na\n```");
        let text = fenced("```\n[x](https://bad.example) @someone\n````");
        assert!(text.starts_with("`````text\n") && text.ends_with("\n`````"));
    }
}
