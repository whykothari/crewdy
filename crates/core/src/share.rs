//! Shares a chat as one web page in a file. The file has no script and loads nothing, so it can only be read. The person
//! sees the same messages first, and picks which ones go in.

use crate::api::{Crewdy, file_name};
use crate::redact::redact;
use crate::{Result, history};
use crewdy_protocol::Exchange;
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

fn section(class: &str, author: &str, body: &str) -> String {
    format!("<section class=\"{class}\"><h2>{}</h2>{body}</section>\n", escape(author))
}

fn page(name: &str, turns: &[Exchange], name_of: impl Fn(&str) -> String) -> String {
    let name = escape(name);
    let mut out = format!("{HEAD}<title>{name}</title>\n</head>\n<body>\n<h1>{name}</h1>\n<small>A read-only copy of a Crewdy chat</small>\n");
    for turn in turns {
        if !turn.prompt.is_empty() {
            let author = history::author(&turn.origin, &name_of).unwrap_or_else(|| "Person".into());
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
    pub(crate) fn share_preview(&self, chat: &str) -> Result<Vec<Exchange>> {
        let turns = clean(history::all(&self.db, chat)?, true);
        if turns.is_empty() { Err("This chat is empty".into()) } else { Ok(turns) }
    }

    /// Writes the picked messages to a file, and returns its path.
    pub(crate) fn share_chat(&self, chat: &str, picked: &[i64], tools: bool) -> Result<Value> {
        let mut turns = clean(history::all(&self.db, chat)?, tools);
        turns.retain(|turn| picked.contains(&turn.id));
        if turns.is_empty() {
            return Err("Pick one message or more".into());
        }
        let name = self.name_of(chat);
        self.export(&file_name(&name, " chat.html"), &page(&name, &turns, |bot| self.name_of(bot)))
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
}
