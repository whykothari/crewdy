//! An agent that uses no plan and no network. Tests drive the whole app with it. In the app it stands in for a bot
//! from an older Crewdy that has no agent yet.

use super::process::Stop;
use super::{Decision, Halt, Harness, Listen, READY, Turn, Update, info};
use crate::DATA_DIR_VAR;
use crate::approvals::{Ask, SHELL};
use crewdy_protocol::{Harness as HarnessInfo, Tokens};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;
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

/// Core has no network code in the app. The real agents call the gateway themselves, and this one has no program to do it.
/// The text that a gateway tool gives, and whether it worked.
fn call_gateway(turn: &Turn, name: &str, input: &str) -> crate::Result<(String, bool)> {
    let access = turn.gateway.ok_or("The gateway does not run")?;
    let input: Value = serde_json::from_str(input)?;
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": input}}).to_string();
    let (host, path) = access.url.trim_start_matches("http://").split_once('/').ok_or("bad address")?;
    let mut stream = TcpStream::connect(host)?;
    write!(
        stream,
        "POST /{path} HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        access.token,
        body.len()
    )?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    let answer: Value = serde_json::from_str(answer.split_once("\r\n\r\n").ok_or("no answer")?.1)?;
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

    fn run(&self, turn: &Turn, listen: &dyn Listen, stop: &Stop) -> Result<(), Halt> {
        if !testing() {
            return Err(Halt::Failed("I have no agent yet. Open Details and choose Claude Code, Codex, or Antigravity.".into()));
        }
        listen.update(Update::Session(turn.session.unwrap_or("test-session").into()));
        listen.update(Update::Model("test-model".into()));
        // A handoff can come before the prompt, and the prompt is always last.
        let prompt = turn.prompt.lines().last().unwrap_or_default();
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
            ("fail", _) => return Err(Halt::Failed("The test agent failed on purpose".into())),
            _ => say(&format!("I am {}, a test agent. You said: {prompt}", turn.bot)),
        }
        listen.update(Update::Tokens(Tokens { input: 10, output: 5 }));
        Ok(())
    }
}
