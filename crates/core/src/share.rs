//! Shares a chat as one web page in a file. The file has no script and loads nothing, so it can only be read. The person
//! sees the same messages first, and picks which ones go in.

use crate::api::{Crewdy, file_name};
use crate::redact::redact;
use crate::{Result, files, history, personal};
use crewdy_protocol::{BotFile, Exchange, ShareDetail, SharePreview, SharedTurn};
use serde_json::Value;

const HEAD: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'">
<style>
:root { color-scheme: light dark; }
body { font: 16px/1.5 system-ui, sans-serif; max-width: 44rem; margin: 3rem auto; padding: 0 1rem; }
h1 { font-size: 1.4rem; margin: 0; }
section { margin: 1.5rem 0; }
h2 { font-size: .85rem; margin: 0 0 .25rem; opacity: .7; }
p, pre { margin: 0; white-space: pre-wrap; overflow-wrap: anywhere; }
pre { font-size: .85rem; border: 1px solid #8886; border-radius: .5rem; padding: .6rem; margin: .5rem 0; }
.me { background: #8882; border-radius: .75rem; padding: .75rem 1rem; }
small { opacity: .7; }
</style>
"#;

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The files stay on this computer. The other person sees only their names.
fn with_names(text: &str, title: &str, files: &[BotFile]) -> String {
    if files.is_empty() { text.into() } else { format!("{text}\n\n{title}: {}", files::names(files)).trim_start().into() }
}

/// The messages as another person will see them. One that a bot still works on can change after the person saw it, so it
/// stays out.
fn clean(turns: Vec<Exchange>, name_of: impl Fn(&str) -> String) -> Vec<SharedTurn> {
    turns
        .into_iter()
        .filter(|turn| !matches!(turn.status.as_str(), "note" | "queued" | "running" | "waiting") && !(turn.prompt.is_empty() && turn.answer.is_empty() && turn.attached.is_empty()))
        .map(|turn| SharedTurn {
            id: turn.id,
            author: history::sender(&turn.origin, "Person", &name_of),
            prompt: redact(&with_names(&turn.prompt, "Attached", &turn.attached)),
            bot: name_of(&turn.bot),
            calls: turn.calls.iter().map(|call| {
                let end = if call.output.is_empty() { String::new() } else { format!("\n\n{}", redact(&call.output)) };
                format!("{}: {}{end}", call.name, redact(&call.input))
            }).collect(),
            answer: redact(&with_names(&turn.answer, "Files", &turn.made)),
        })
        .collect()
}

/// What names a person in the messages and in the name of the chat, each text once.
fn details(turns: &[SharedTurn], name: &str, home: &str) -> Vec<ShareDetail> {
    let mut found: Vec<ShareDetail> = Vec::new();
    let mut look = |text: &str, id: i64, tool: bool| {
        personal::hide(text, home, |kind, text, mark| {
            let at = found.iter().position(|detail| detail.text == text).unwrap_or_else(|| {
                found.push(ShareDetail { kind: kind.into(), text: text.into(), mark: mark.into(), ..ShareDetail::default() });
                found.len() - 1
            });
            let places = if tool { &mut found[at].tools } else { &mut found[at].turns };
            if places.last() != Some(&id) {
                places.push(id);
            }
            true
        });
    };
    for turn in turns {
        // The name of the chat is in the file with each message.
        for text in [&turn.prompt, &turn.answer, &turn.author, &turn.bot, name] {
            look(text, turn.id, false);
        }
        for text in &turn.calls {
            look(text, turn.id, true);
        }
    }
    found
}

/// Runs `hidden` over each text of the messages.
fn conceal(turns: &mut [SharedTurn], hidden: impl Fn(&str) -> String) {
    for turn in turns {
        for text in [&mut turn.author, &mut turn.prompt, &mut turn.bot, &mut turn.answer].into_iter().chain(&mut turn.calls) {
            *text = hidden(text);
        }
    }
}

fn section(class: &str, author: &str, body: &str) -> String {
    format!("<section class=\"{class}\"><h2>{}</h2>{body}</section>\n", escape(author))
}

fn page(name: &str, turns: &[SharedTurn], tools: bool) -> String {
    let name = escape(name);
    let mut out = format!("{HEAD}<title>{name}</title>\n</head>\n<body>\n<h1>{name}</h1>\n<small>A read-only copy of a Crewdy chat</small>\n");
    for turn in turns {
        if !turn.prompt.is_empty() {
            out += &section("me", &turn.author, &format!("<p>{}</p>", escape(&turn.prompt)));
        }
        let calls = turn.calls.iter().filter(|_| tools).map(|call| format!("<pre>{}</pre>", escape(call)));
        let answer = Some(&turn.answer).filter(|answer| !answer.is_empty()).map(|answer| format!("<p>{}</p>", escape(answer)));
        let body: String = calls.chain(answer).collect();
        if !body.is_empty() {
            out += &section("bot", &turn.bot, &body);
        }
    }
    out + "</body>\n</html>\n"
}

impl Crewdy {
    /// The texts of the file, without the details in `hide`. No `hide` takes out each detail.
    pub(crate) fn share_preview(&self, chat: &str, hide: Option<&[String]>) -> Result<SharePreview> {
        let name_of = |id: &str| Some(self.name_of(id)).filter(|name| name != id).unwrap_or_else(|| "Deleted bot".into());
        let mut turns = clean(history::all(&self.db, chat)?, name_of);
        if turns.is_empty() {
            return Err("This chat has no finished message".into());
        }
        let (name, home) = (self.name_of(chat), personal::home());
        let details = details(&turns, &name, &home);
        let hidden = |text: &str| personal::hide(text, &home, |_, text, _| hide.is_none_or(|hide| hide.iter().any(|hidden| hidden == text)));
        conceal(&mut turns, hidden);
        Ok(SharePreview { name: hidden(&name), turns, details })
    }

    /// Writes the picked messages to a file, and returns its path. `hide` has texts from the details of the preview.
    pub(crate) fn share_chat(&self, chat: &str, picked: &[i64], tools: bool, hide: &[String]) -> Result<Value> {
        let SharePreview { name, mut turns, .. } = self.share_preview(chat, Some(hide))?;
        turns.retain(|turn| picked.contains(&turn.id));
        if turns.is_empty() {
            return Err("Pick one message or more".into());
        }
        self.export(&file_name(&name, " chat.html"), &page(&name, &turns, tools))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crewdy_protocol::ToolCall;

    #[test]
    fn a_shared_page_runs_nothing_and_holds_no_key() {
        let key = format!("ghp_{}", "a1B2".repeat(9));
        let turn = Exchange {
            id: 1, bot: "b1".into(), prompt: "<script>alert(1)</script>".into(), answer: format!("Use {key} <b>"), status: "done".into(), origin: "user".into(),
            calls: vec![ToolCall { name: "Shell".into(), input: "ls".into(), output: "a\"b".into(), ..ToolCall::default() }],
            ..Exchange::default()
        };
        let note = Exchange { status: "note".into(), answer: "Switched".into(), ..Exchange::default() };
        let open = Exchange { status: "running".into(), answer: "Half".into(), ..turn.clone() };
        let turns = clean(vec![turn, note, open], |_| "Ada".into());
        let page_with = |tools| page("Ada & Co", &turns, tools);
        let full = page_with(true);
        assert!(full.contains("&lt;script&gt;alert(1)") && !full.contains("<script") && !full.contains(&key) && !full.contains("Switched") && !full.contains("Half"));
        assert!(full.contains("<title>Ada &amp; Co</title>") && full.contains("Shell: ls\n\na&quot;b") && !page_with(false).contains("Shell"));
        assert!(!full.contains("http://") && !full.contains("https://"));
    }

    #[test]
    fn the_person_picks_which_details_go() {
        let turn = SharedTurn {
            id: 7, author: "Samlee (outside Crewdy)".into(), prompt: "Mail sam@example.com and lee@example.com".into(), bot: "Ada".into(),
            calls: vec!["Shell: call 416-555-0199\n\nsam@example.com".into()], answer: "Saved in /Users/samlee/notes, not in /Users/samleeson/notes. Bye, Samlee".into(),
        };
        let found = details(std::slice::from_ref(&turn), "Ada", "/Users/samlee");
        let shown: Vec<_> = found.iter().map(|detail| (detail.kind.as_str(), detail.text.as_str(), detail.mark.as_str(), detail.turns.len(), detail.tools.len())).collect();
        let wanted = [
            ("email", "sam@example.com", "[email]", 1, 1), ("email", "lee@example.com", "[email]", 1, 0), ("folder", "/Users/samlee", "~", 1, 0),
            ("name", "Samlee", "[name]", 1, 0), ("phone", "416-555-0199", "[phone]", 0, 1),
        ];
        assert_eq!(shown, wanted);
        let mut turns = [turn];
        conceal(&mut turns, |text| personal::hide(text, "/Users/samlee", |_, text, _| ["sam@example.com", "/Users/samlee", "Samlee", "and"].contains(&text)));
        let [turn] = turns;
        assert_eq!((turn.author.as_str(), turn.prompt.as_str()), ("[name] (outside Crewdy)", "Mail [email] and lee@example.com"));
        assert_eq!((turn.calls[0].as_str(), turn.answer.as_str()), ("Shell: call 416-555-0199\n\n[email]", "Saved in ~/notes, not in /Users/samleeson/notes. Bye, [name]"));
    }

    #[test]
    fn a_file_goes_only_by_its_name() {
        let file = |path: &str, name: &str| BotFile { path: path.into(), name: name.into(), ..BotFile::default() };
        let turn = Exchange { status: "done".into(), attached: vec![file("attached/a.png", "a.png")], ..Exchange::default() };
        let answered = Exchange { answer: "Done".into(), made: vec![file("site/b.html", "b.html")], ..turn.clone() };
        let turns = clean(vec![turn, answered], |_| "Ada".into());
        assert_eq!((turns[0].prompt.as_str(), turns[0].answer.as_str()), ("Attached: a.png", ""));
        assert_eq!(turns[1].answer, "Done\n\nFiles: b.html");
    }

    #[test]
    fn a_prompt_names_who_wrote_it() {
        let author = |origin: &str| {
            let turn = Exchange { prompt: "Hi".into(), status: "done".into(), origin: origin.into(), ..Exchange::default() };
            clean(vec![turn], |id| if id == "b2" { "Rex".into() } else { "Ada".into() }).remove(0).author
        };
        assert_eq!(["user", "routine:4", "bot:b2", "outside:Desk", "idea"].map(author), ["Person", "Routine", "Rex", "Desk (outside Crewdy)", "Idea of the bot, which the person started"]);
    }
}
