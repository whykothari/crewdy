//! The local page that shows what Crewdy has set up.
//! It has its own loopback port, because the tunnel forwards everything on the bridge port.

use crate::{Result, bridge};
use axum::response::Html;
use axum::{Router, routing::get};
use serde::Serialize;
use std::net::TcpListener;

const STYLE: &str = "
:root { --bg:#f6f6f3; --card:#fff; --text:#1f1f1c; --muted:#6b6a64; --line:#e4e3dc;
        --ok:#0f6e56; --no:#b4561f; --accent:#e6f1ee; }
@media (prefers-color-scheme: dark) {
  :root { --bg:#1b1b19; --card:#262623; --text:#ecebe4; --muted:#a3a198; --line:#3a3a36;
          --ok:#5dcaa5; --no:#f0997b; --accent:#20362f; } }
* { box-sizing:border-box; }
body { margin:0; background:var(--bg); color:var(--text); font:16px/1.5 -apple-system,sans-serif; }
main { max-width:760px; margin:0 auto; padding:32px 16px; }
h1 { font-size:26px; font-weight:600; margin:0 0 16px; }
h2 { font-size:17px; font-weight:600; margin:0 0 8px; }
.next { background:var(--accent); border-radius:12px; padding:16px 20px; margin:0 0 16px; font-size:18px; }
.next small { display:block; color:var(--muted); font-size:13px; }
code { font:15px ui-monospace,monospace; }
.grid { display:grid; grid-template-columns:repeat(auto-fit,minmax(280px,1fr)); gap:16px; margin:0 0 16px; }
.card { background:var(--card); border:1px solid var(--line); border-radius:12px; padding:16px 20px; }
ul { list-style:none; margin:0; padding:0; }
li { display:flex; justify-content:space-between; gap:16px; padding:8px 0; border-top:1px solid var(--line); }
li:first-child { border-top:0; }
.ok { color:var(--ok); white-space:nowrap; } .no { color:var(--no); white-space:nowrap; }
.detail { overflow-wrap:anywhere; text-align:right; }
";

#[derive(Serialize)]
pub struct Assistant {
    /// The host product, such as Dot.
    pub name: String,
    /// The fixed ID of the bot.
    pub bot: String,
    /// The name Crewdy shows, which is also the wake word.
    pub word: String,
    /// The name on the host platform.
    pub host_name: String,
    pub icon: Option<u64>,
    /// The voice that reads the replies. None is the system voice.
    pub voice: Option<String>,
    pub speed: f32,
    /// Why the shown name cannot be a wake word, if it cannot.
    pub name_problem: Option<String>,
    pub alias_name: Option<String>,
    pub alias_icon: Option<u64>,
    pub has_word: bool,
    pub signed_in: bool,
    pub wake_ready: bool,
    pub primary: bool,
    pub pinned: bool,
    pub hidden: bool,
    pub unread: bool,
}

#[derive(Serialize)]
pub struct Setup {
    pub models: bool,
    pub voice: bool,
    pub address: Option<String>,
    pub words: Vec<String>,
    pub assistants: Vec<Assistant>,
}

const ALL_SET: &str = "All set. Say a name, then your prompt";

fn shared_step(setup: &Setup) -> Option<String> {
    if !setup.models {
        return Some("Run <code>./scripts/fetch-models.sh</code>".into());
    }
    if setup.address.is_none() {
        return Some(
            "Wait for the tunnel. If it does not start, run <code>brew install cloudflared</code>"
                .into(),
        );
    }
    None
}

/// Bot names come from the host platforms, so the HTML steps escape them.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn own_step(assistant: &Assistant) -> Option<String> {
    let name = escape(&assistant.name);
    if let Some(problem) = &assistant.name_problem {
        return Some(format!(
            "Set an alias name that Crewdy can hear. {}",
            escape(problem)
        ));
    }
    if !assistant.has_word {
        return Some(format!(
            "Choose Teach wake name, and say “{}” 5 times",
            escape(&assistant.word)
        ));
    }
    if !assistant.signed_in {
        return Some(format!(
            "Choose Copy setup prompt, and paste it into {name}"
        ));
    }
    if !assistant.wake_ready {
        return Some(if assistant.name == bridge::GROK_HOST {
            let id = assistant.bot.to_lowercase();
            format!(
                "Put the Grok routine URL and key in the Keychain as <code>crewdy-{id}-url</code> \
                 and <code>crewdy-{id}-key</code>, as the README shows"
            )
        } else {
            format!("Ask {name} to subscribe to the Crewdy event")
        });
    }
    None
}

/// The first missing item for the whole Mac.
pub fn next_step(setup: &Setup) -> String {
    shared_step(setup)
        .or_else(|| setup.assistants.iter().find_map(own_step))
        .unwrap_or_else(|| ALL_SET.into())
}

/// Shows the last page while that assistant still exists, else the first one.
pub fn shown_page<'a>(setup: &'a Setup, last: Option<&str>) -> &'a str {
    let bots = setup.assistants.iter().map(|a| a.bot.as_str());
    bots.clone()
        .find(|bot| Some(*bot) == last)
        .or(bots.clone().next())
        .unwrap_or_default()
}

fn row(label: &str, ok: bool, yes: &str, no: &str) -> String {
    let (class, text) = if ok { ("ok", yes) } else { ("no", no) };
    format!("<li><span>{label}</span><span class={class}>{text}</span></li>")
}

pub fn page(setup: &Setup) -> String {
    let cards: String = setup
        .assistants
        .iter()
        .map(|a| {
            format!(
                "<section class=card><h2>{}</h2><ul>{}{}{}</ul></section>",
                escape(&a.name),
                row(
                    &format!("Wake word “{}”", escape(&a.word)),
                    a.has_word,
                    "Added",
                    "Missing"
                ),
                row("Plugin", a.signed_in, "Signed in", "Not connected"),
                row("Wake route", a.wake_ready, "Ready", "Not ready"),
            )
        })
        .collect();
    let words = if setup.words.is_empty() {
        "None".to_string()
    } else {
        setup.words.join(", ")
    };
    let tunnel = setup.address.as_deref().unwrap_or("Not running");
    format!(
        "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport \
         content='width=device-width,initial-scale=1'><meta http-equiv=refresh content=3>\
         <title>Crewdy setup</title><style>{STYLE}</style><main><h1>Crewdy setup</h1>\
         <p class=next><small>Next step</small>{next}</p><div class=grid>{cards}</div>\
         <section class=card><h2>This Mac</h2><ul>{models}{voice}\
         <li><span>Wake words</span><span class=detail>{words}</span></li>\
         <li><span>Tunnel</span><span class=detail>{tunnel}</span></li></ul></section></main></html>",
        next = next_step(setup),
        models = row("Speech models", setup.models, "Installed", "Missing"),
        voice = row("Voice print", setup.voice, "Saved", "Missing"),
    )
}

/// Runs the page on this thread until the process ends.
pub fn serve<F>(listener: TcpListener, snapshot: F) -> Result<()>
where
    F: Fn() -> Setup + Clone + Send + Sync + 'static,
{
    let router = Router::new().route(
        "/",
        get(move || {
            let snapshot = snapshot.clone();
            async move { Html(page(&snapshot())) }
        }),
    );
    bridge::run(listener, router)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete() -> Setup {
        let assistant = |name: &str, bot: &str, word: &str| Assistant {
            name: name.into(),
            bot: bot.into(),
            word: word.into(),
            host_name: word.into(),
            icon: None,
            voice: None,
            speed: 1.0,
            name_problem: None,
            alias_name: None,
            alias_icon: None,
            has_word: true,
            signed_in: true,
            wake_ready: true,
            primary: false,
            pinned: false,
            hidden: false,
            unread: false,
        };
        Setup {
            models: true,
            voice: true,
            address: Some("https://a.trycloudflare.com".into()),
            words: vec!["NOVA".into(), "GROK".into()],
            assistants: vec![
                assistant("Dot", "NOVA", "Nova"),
                assistant("Grok Bot", "GROK", "Grok"),
            ],
        }
    }

    #[test]
    fn the_next_step_is_the_first_missing_item() {
        let mut setup = complete();
        assert!(next_step(&setup).starts_with("All set"));
        setup.assistants[1].wake_ready = false;
        assert!(next_step(&setup).contains("<code>crewdy-grok-url</code>"));
        setup.assistants[1].signed_in = false;
        assert!(next_step(&setup).contains("paste it into Grok Bot"));
        setup.assistants[0].has_word = false;
        assert!(next_step(&setup).contains("say “Nova” 5 times"));
        setup.address = None;
        assert!(next_step(&setup).contains("tunnel"));
        setup.models = false;
        assert!(next_step(&setup).contains("fetch-models"));
    }

    #[test]
    fn a_host_name_that_crewdy_cannot_hear_asks_for_an_alias_and_is_escaped() {
        let mut setup = complete();
        setup.assistants[0].word = "<b>Nova 2</b>".into();
        setup.assistants[0].name_problem = Some("Use English letters and spaces only".into());
        assert!(next_step(&setup).starts_with("Set an alias name"));
        setup.assistants[0].name_problem = None;
        setup.assistants[0].has_word = false;
        assert!(next_step(&setup).contains("&lt;b&gt;Nova 2&lt;/b&gt;"));
        assert!(!page(&setup).contains("<b>Nova"));
    }

    #[test]
    fn the_window_opens_the_last_page_or_the_first() {
        let setup = complete();
        assert_eq!(shown_page(&setup, Some("GROK")), "GROK");
        assert_eq!(shown_page(&setup, None), "NOVA");
        assert_eq!(shown_page(&setup, Some("REMOVED")), "NOVA");
    }

    #[test]
    fn the_page_shows_each_item() {
        let mut setup = complete();
        setup.assistants[0].signed_in = false;
        let html = page(&setup);
        assert!(html.contains("Not connected"));
        assert!(html.contains("NOVA, GROK"));
        assert!(html.contains("https://a.trycloudflare.com"));
    }
}
