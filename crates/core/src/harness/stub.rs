//! An agent that uses no plan and no network. Tests drive the whole app with it. In the app it stands in for a bot
//! from an older Crewdy that has no agent yet.

use super::process::Stop;
use super::{Decision, Halt, Harness, Listen, READY, Turn, Update, check_choice, info};
use crate::{DATA_DIR_VAR, gateway, ideas};
use crate::approvals::{Ask, SHELL};
use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use crewdy_protocol::{Harness as HarnessInfo, Limit, Model, Tokens, Usage};
use serde_json::{Value, json};
use std::thread;
use std::time::Duration;

const WORD: Duration = Duration::from_millis(100);
const SLOW_WORDS: usize = 600;

pub struct Stub;

impl Stub {
    pub const ID: &str = "stub";
}

/// True in `crewdy serve --test` and in tests, which use a temp data folder.
pub fn testing() -> bool {
    cfg!(test) || std::env::var_os(DATA_DIR_VAR).is_some()
}

/// The text that a gateway tool gives, and whether it worked. The real agents call the gateway themselves.
fn call_gateway(turn: &Turn, name: &str, input: &str) -> crate::Result<(String, bool)> {
    let access = turn.gateway.ok_or("The gateway does not run")?;
    let input: Value = serde_json::from_str(input)?;
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": input}}).to_string();
    let port = access.url.trim_end_matches(gateway::PATH).rsplit(':').next().ok_or("bad address")?.parse()?;
    let answer: Value = serde_json::from_str(&gateway::post(port, &access.token, &body)?.1)?;
    let result = &answer["result"];
    Ok((result["content"][0]["text"].as_str().unwrap_or_default().into(), result["isError"] == false))
}

impl Harness for Stub {
    fn id(&self) -> &'static str {
        Self::ID
    }

    fn name(&self) -> &'static str {
        if testing() { "Test agent" } else { "No agent yet" }
    }

    fn check(&self) -> HarnessInfo {
        info(self, READY, "", "")
    }

    fn models(&self) -> Result<Vec<Model>, Halt> {
        let model = |id: &str, name: &str, about: &str, efforts: &[&str]| Model {
            id: id.into(),
            name: name.into(),
            about: about.into(),
            efforts: efforts.iter().map(|effort| effort.to_string()).collect(),
            is_default: id.is_empty(),
            ..Model::default()
        };
        Ok(if testing() {
            vec![
                model("", "Test model", "The model with no choice", &["low", "high"]),
                model("test-large", "Test Large", "Best for hard work", &["low", "medium", "high"]),
                model("test-small", "Test Small", "Fast, with no levels", &[]),
            ]
        } else {
            Vec::new()
        })
    }

    fn usage(&self) -> Result<Option<Usage>, Halt> {
        let limits = vec![Limit { name: "Week".into(), used: 62.0, resets: 1_893_456_000 }];
        Ok(testing().then(|| Usage { plan: "test".into(), limits, ..Usage::default() }))
    }

    fn run(&self, turn: &Turn, listen: &dyn Listen, stop: &Stop) -> Result<(), Halt> {
        if !testing() {
            return Err(Halt::Failed("I have no agent yet. Open Details and choose Claude Code, Codex, or Antigravity.".into()));
        }
        listen.update(Update::Session(turn.session.unwrap_or("test-session").into()));
        check_choice(self, &self.models()?, turn)?;
        let model = if turn.model.is_empty() { "test-model" } else { turn.model };
        listen.update(Update::Model(if turn.effort.is_empty() { model.into() } else { format!("{model} {}", turn.effort) }));
        if turn.prompt.starts_with(ideas::ROUND) {
            // A test writes what the bot tries in a round in its instructions.
            for line in turn.instructions.lines().filter(|line| line.starts_with("tool ") || line.starts_with("run ")) {
                Self::answer(turn, line, listen, stop)?;
            }
        } else {
            // A handoff can come before the prompt, and the prompt is always last.
            Self::answer(turn, turn.prompt.lines().last().unwrap_or_default(), listen, stop)?;
        }
        listen.update(Update::Tokens(Tokens { input: 10, output: 5 }));
        Ok(())
    }
}

impl Stub {
    fn answer(turn: &Turn, prompt: &str, listen: &dyn Listen, stop: &Stop) -> Result<(), Halt> {
        let say = |text: &str| listen.update(Update::Text(text.into()));
        match prompt.split_once(' ').unwrap_or((prompt, "")) {
            ("run", command) => {
                listen.update(Update::Tool { id: "call-1".into(), name: SHELL.into(), input: command.into() });
                let ask = Ask {
                    call: "call-1".into(),
                    tool: SHELL.into(),
                    input: command.into(),
                    flagged: true,
                    reviewed: true,
                    ..Ask::default()
                };
                let ran = listen.ask(ask) != Decision::Refuse;
                stop.check()?;
                let output = if ran { "ok" } else { "refused" };
                listen.update(Update::ToolEnd { id: "call-1".into(), output: output.into(), ok: ran });
                stop.check()?;
                say(if ran { "Done" } else { "I did not run it" });
            }
            ("slow", _) => {
                for count in 1..=SLOW_WORDS {
                    stop.check()?;
                    say(&format!("word {count} "));
                    thread::sleep(WORD);
                }
            }
            // `tool create_task {"title": "x"}` calls a tool of the gateway, as a real agent does.
            ("tool", call) => {
                let (name, input) = call.split_once(' ').unwrap_or((call, "{}"));
                let id = format!("call-{name}");
                listen.update(Update::Tool { id: id.clone(), name: name.into(), input: input.into() });
                let (output, ok) = call_gateway(turn, name, input).unwrap_or_else(|error| (error.to_string(), false));
                listen.update(Update::ToolEnd { id, output: output.clone(), ok });
                stop.check()?;
                say(&output);
            }
            // `write notes/a.md hello` makes a file in the bot's folder. A text that starts with "base64:" gives its bytes.
            ("write", rest) => {
                let (path, text) = rest.split_once(' ').unwrap_or((rest, ""));
                let place = turn.folder.join(path);
                std::fs::create_dir_all(place.parent().ok_or("no folder")?)?;
                let bytes = text.strip_prefix("base64:").map(|data| BASE64_STANDARD.decode(data)).transpose()?;
                std::fs::write(place, bytes.unwrap_or_else(|| text.into()))?;
                say(&format!("I wrote {path}"));
            }
            ("read", path) => say(&format!("{path} says: {}", std::fs::read_to_string(turn.folder.join(path))?)),
            ("fail", _) => return Err(Halt::Failed("The test agent failed on purpose".into())),
            _ => {
                say(&format!("I am {}, a test agent. You said: {prompt}", turn.bot));
                if !turn.files.is_empty() {
                    say(&format!("\n\nI see {}.", turn.files.iter().map(|file| file.media).collect::<Vec<_>>().join(", ")));
                }
            }
        }
        Ok(())
    }
}
