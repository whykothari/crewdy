//! Shares a chat as one web page in a file. The file has no script and loads nothing, so it can only be read. The person
//! sees the same messages first, and picks which ones go in.

use crate::api::{Crewdy, file_name};
use crate::redact::redact;
use crate::{Result, history, personal};
use crewdy_protocol::{Exchange, ShareDetail, SharePreview};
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

/// The messages as another person will see them.
fn clean(turns: Vec<Exchange>, tools: bool) -> Vec<Exchange> {
    let shown = turns.into_iter().filter(|turn| turn.status != "note" && !(turn.prompt.is_empty() && turn.answer.is_empty()));
    shown
        .map(|mut turn| {
            turn.prompt = redact(&turn.prompt);
            turn.answer = redact(&turn.answer);
            turn.error = String::new();
            turn.calls = if tools { std::mem::take(&mut turn.calls) } else { Vec::new() };
            for call in &mut turn.calls {
                call.input = redact(&call.input);
                call.output = redact(&call.output);
            }
            turn
        })
        .collect()
}

/// What names a person in the messages and in the names, each text once.
fn details(turns: &[Exchange], names: &[String], home: &str) -> Vec<ShareDetail> {
    let mut found: Vec<ShareDetail> = Vec::new();
    let texts = turns.iter().flat_map(|turn| {
        let calls = turn.calls.iter().flat_map(|call| [&call.input, &call.output]);
        [&turn.prompt, &turn.answer].into_iter().chain(calls)
    });
    for text in texts.chain(names) {
        personal::hide(text, home, |kind, text, mark| {
            if !found.iter().any(|detail| detail.text == text) {
                found.push(ShareDetail { kind: kind.into(), text: text.into(), mark: mark.into() });
            }
            true
        });
    }
    found
}

/// Runs `hidden` over each text of the messages that the page shows. The origin can hold the name of an outside agent.
fn conceal(turns: &mut [Exchange], hidden: impl Fn(&str) -> String) {
    for turn in turns {
        let calls = turn.calls.iter_mut().flat_map(|call| [&mut call.input, &mut call.output]);
        for text in [&mut turn.prompt, &mut turn.answer, &mut turn.origin].into_iter().chain(calls) {
            *text = hidden(text);
        }
    }
}

fn section(class: &str, author: &str, body: &str) -> String {
    format!("<section class=\"{class}\"><h2>{}</h2>{body}</section>\n", escape(author))
}

fn page(name: &str, turns: &[Exchange], name_of: impl Fn(&str) -> String) -> String {
    let name = escape(name);
    let mut out = format!("{HEAD}<title>{name}</title>\n</head>\n<body>\n<h1>{name}</h1>\n<small>A read-only copy of a Crewdy chat</small>\n");
    for turn in turns {
        if !turn.prompt.is_empty() {
            let author = history::sender(&turn.origin, "Person", &name_of);
            out += &section("me", &author, &format!("<p>{}</p>", escape(&turn.prompt)));
        }
        let mut body = String::new();
        for call in &turn.calls {
            let end = if call.output.is_empty() { String::new() } else { format!("\n\n{}", call.output) };
            body += &format!("<pre>{}</pre>", escape(&format!("{}: {}{end}", call.name, call.input)));
        }
        if !turn.answer.is_empty() {
            body += &format!("<p>{}</p>", escape(&turn.answer));
        }
        if !body.is_empty() {
            out += &section("bot", &name_of(&turn.bot), &body);
        }
    }
    out + "</body>\n</html>\n"
}

impl Crewdy {
    pub(crate) fn share_preview(&self, chat: &str) -> Result<SharePreview> {
        let turns = clean(history::all(&self.db, chat)?, true);
        if turns.is_empty() {
            return Err("This chat is empty".into());
        }
        let name_of = |id: &str| self.name_of(id);
        let authors = turns.iter().flat_map(|turn| [name_of(&turn.bot), history::sender(&turn.origin, "", name_of)]);
        let names: Vec<String> = authors.chain([name_of(chat)]).collect();
        Ok(SharePreview { details: details(&turns, &names, &personal::home()), turns })
    }

    /// Writes the picked messages to a file, and returns its path. `hide` has texts from the details of the preview.
    pub(crate) fn share_chat(&self, chat: &str, picked: &[i64], tools: bool, hide: &[String]) -> Result<Value> {
        let mut turns = clean(history::all(&self.db, chat)?, tools);
        turns.retain(|turn| picked.contains(&turn.id));
        if turns.is_empty() {
            return Err("Pick one message or more".into());
        }
        let home = personal::home();
        let hidden = |text: &str| personal::hide(text, &home, |_, text, _| hide.iter().any(|hidden| hidden == text));
        conceal(&mut turns, hidden);
        let name = hidden(&self.name_of(chat));
        self.export(&file_name(&name, " chat.html"), &page(&name, &turns, |bot| hidden(&self.name_of(bot))))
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
        let page_with = |tools| page("Ada & Co", &clean(vec![turn.clone(), note.clone()], tools), |_| "Ada".into());
        let full = page_with(true);
        assert!(full.contains("&lt;script&gt;alert(1)") && !full.contains("<script") && !full.contains(&key) && !full.contains("Switched"));
        assert!(full.contains("<title>Ada &amp; Co</title>") && full.contains("Shell: ls\n\na&quot;b") && !page_with(false).contains("Shell"));
        assert!(!full.contains("http://") && !full.contains("https://"));
    }

    #[test]
    fn the_person_picks_which_details_go() {
        let turn = Exchange {
            prompt: "Mail sam@example.com and lee@example.com".into(), answer: "Saved in /Users/samlee/notes. Bye, Samlee".into(), origin: "outside:Samlee".into(),
            calls: vec![ToolCall { input: "call 416-555-0199".into(), output: "sam@example.com".into(), ..ToolCall::default() }],
            ..Exchange::default()
        };
        let found = details(std::slice::from_ref(&turn), &["Samlee".into(), "Ada".into()], "/Users/samlee");
        let shown: Vec<_> = found.iter().map(|detail| (detail.kind.as_str(), detail.text.as_str(), detail.mark.as_str())).collect();
        let wanted = [
            ("email", "sam@example.com", "[email]"), ("email", "lee@example.com", "[email]"), ("folder", "/Users/samlee", "~"), ("name", "Samlee", "[name]"),
            ("phone", "416-555-0199", "[phone]"),
        ];
        assert_eq!(shown, wanted);
        let mut turns = vec![turn];
        conceal(&mut turns, |text| personal::hide(text, "/Users/samlee", |_, text, _| ["sam@example.com", "/Users/samlee", "Samlee", "and"].contains(&text)));
        assert_eq!((turns[0].prompt.as_str(), turns[0].answer.as_str()), ("Mail [email] and lee@example.com", "Saved in ~/notes. Bye, [name]"));
        assert_eq!((turns[0].calls[0].input.as_str(), turns[0].calls[0].output.as_str()), ("call 416-555-0199", "[email]"));
        assert_eq!(turns[0].origin, "outside:[name]");
    }

    #[test]
    fn a_prompt_names_who_wrote_it() {
        let author = |origin: &str| {
            let turn = Exchange { prompt: "Hi".into(), status: "done".into(), origin: origin.into(), ..Exchange::default() };
            let page = page("x", &[turn], |id| if id == "b2" { "Rex".into() } else { "Ada".into() });
            page.split("<h2>").nth(1).and_then(|rest| rest.split("</h2>").next()).unwrap().to_string()
        };
        assert_eq!(["user", "routine:4", "bot:b2", "outside:Desk"].map(author), ["Person", "Routine", "Rex", "Desk (outside Crewdy)"]);
    }
}
