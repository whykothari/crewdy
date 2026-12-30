//! Claude Code through `claude -p` with JSON lines in and out, the mode that Anthropic's Agent SDK uses.
//!
//! Claude Code reviews each action itself ("auto"). Before that review it calls the hook that Crewdy adds, so Crewdy
//! sees every tool call and can stop a sensitive one. An action that the review flags comes as `can_use_tool`.

use super::process::{self, Agent, Stop};
use super::{Decision, Halt, Harness, Listen, MISSING, READY, SIGNED_OUT, Turn, Update, detail, info};
use crate::approvals::{Ask, EDIT, SHELL};
use crate::gateway::{Access, NAME};
use crewdy_protocol::{Harness as HarnessInfo, Tokens};
use serde_json::{Value, json};
use std::path::PathBuf;

const PROGRAM: &str = "claude";
/// Tools for work in the bot's folder and on the web. The rest, such as messages to other agents, stay off.
const TOOLS: &str = "Bash,Edit,Read,Write,Glob,Grep,WebFetch,WebSearch";
/// The hook waits as long as an approval, and a little more.
const HOOK_SECONDS: u64 = 31 * 60;
const REFUSED: &str = "The person refused this action. Do not try it another way. Say what you could not do.";
/// Claude Code puts this in place of a model name when a line comes from the program itself.
const NO_MODEL: &str = "<synthetic>";

pub struct Claude;

/// Claude Code puts this in front of each tool of the gateway.
const GATEWAY_TOOL: &str = "mcp__crewdy__";

/// The tool names that every agent shares in Crewdy.
fn tool_name(name: &str) -> &str {
    let name = name.strip_prefix(GATEWAY_TOOL).unwrap_or(name);
    match name {
        "Bash" => SHELL,
        "Edit" | "Write" => EDIT,
        other => other,
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().filter_map(|part| part["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

fn halt(error: &str) -> Halt {
    if error.contains("No conversation found") {
        return Halt::NoSession;
    }
    if error.contains("Not logged in") || error.contains("/login") {
        return Halt::Failed("Claude Code is signed out. Run claude in a terminal and sign in, then try again.".into());
    }
    Halt::Failed(if error.is_empty() { "Claude Code gave no answer".into() } else { error.into() })
}

const CONFIG_START: &str = "gateway-";

/// The gateway goes to Claude Code in a file and not as an argument, because every user can read the arguments of a
/// program. The file goes away with the turn.
struct ConfigFile(PathBuf);

impl ConfigFile {
    fn new(gateway: &Access) -> crate::Result<Self> {
        let file = Self(crate::data_dir().join(format!("{CONFIG_START}{}.json", crate::new_token()?)));
        std::fs::write(&file.0, "")?;
        crate::only_mine(&file.0)?;
        let server = json!({"type": "http", "url": gateway.url, "headers": {"Authorization": format!("Bearer {}", gateway.token)}});
        std::fs::write(&file.0, json!({"mcpServers": {NAME: server}}).to_string())?;
        Ok(file)
    }
}

/// Deletes the files that a crash left behind. Their tokens do not work any more.
pub fn remove_old_configs() {
    let files = std::fs::read_dir(crate::data_dir()).into_iter().flatten().flatten();
    for file in files.filter(|file| file.file_name().to_string_lossy().starts_with(CONFIG_START)) {
        let _ = std::fs::remove_file(file.path());
    }
}

impl Drop for ConfigFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Reads the messages of one turn.
#[derive(Default)]
struct Reader {
    /// Tool calls with no result yet.
    open: usize,
    /// An error line from the program, such as "Not logged in".
    problem: String,
}

impl Reader {
    /// Reads one message. True when the turn is done.
    fn read(&mut self, message: &Value, listen: &dyn Listen) -> Result<bool, Halt> {
        // A line from a helper agent is not the bot's reply.
        if message["parent_tool_use_id"].is_string() {
            return Ok(false);
        }
        match message["type"].as_str().unwrap_or_default() {
            "system" if message["subtype"] == "init" => {
                if let Some(id) = message["session_id"].as_str() {
                    listen.update(Update::Session(id.into()));
                }
                if let Some(model) = message["model"].as_str() {
                    listen.update(Update::Model(model.into()));
                }
            }
            "stream_event" => {
                let event = &message["event"];
                match event["type"].as_str() {
                    Some("content_block_start") if event["content_block"]["type"] == "text" => listen.update(Update::Break),
                    Some("content_block_delta") => {
                        if let Some(text) = event["delta"]["text"].as_str() {
                            listen.update(Update::Text(text.into()));
                        }
                    }
                    _ => {}
                }
            }
            "assistant" => {
                let content = &message["message"]["content"];
                if message["message"]["model"] == NO_MODEL {
                    self.problem = text(content);
                }
                for part in content.as_array().into_iter().flatten().filter(|part| part["type"] == "tool_use") {
                    self.open += 1;
                    listen.update(Update::Tool {
                        id: part["id"].as_str().unwrap_or_default().into(),
                        name: tool_name(part["name"].as_str().unwrap_or_default()).into(),
                        input: detail(&part["input"]),
                    });
                }
            }
            "user" => {
                let content = &message["message"]["content"];
                for part in content.as_array().into_iter().flatten().filter(|part| part["type"] == "tool_result") {
                    self.open = self.open.saturating_sub(1);
                    listen.update(Update::ToolEnd {
                        id: part["tool_use_id"].as_str().unwrap_or_default().into(),
                        output: text(&part["content"]),
                        ok: part["is_error"] != true,
                    });
                }
            }
            "result" => {
                let usage = &message["usage"];
                let count = |name: &str| usage[name].as_u64().unwrap_or(0);
                listen.update(Update::Tokens(Tokens {
                    input: count("input_tokens") + count("cache_creation_input_tokens") + count("cache_read_input_tokens"),
                    output: count("output_tokens"),
                }));
                if message["is_error"] == true || !self.problem.is_empty() {
                    let errors = message["errors"].as_array().map(|all| {
                        all.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")
                    });
                    let error = errors.filter(|e| !e.is_empty()).or_else(|| message["result"].as_str().map(Into::into));
                    return Err(halt(if self.problem.is_empty() { error.as_deref().unwrap_or_default() } else { &self.problem }));
                }
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    }
}

/// The answer to a request from Claude Code, or none for a request that Crewdy does not know.
fn answer(request: &Value, listen: &dyn Listen) -> Option<Value> {
    let hook = match request["subtype"].as_str()? {
        "hook_callback" => true,
        "can_use_tool" => false,
        _ => return None,
    };
    let (tool, input, call) = if hook {
        let event = &request["input"];
        (&event["tool_name"], &event["tool_input"], &event["tool_use_id"])
    } else {
        (&request["tool_name"], &request["input"], &request["tool_use_id"])
    };
    let decision = listen.ask(Ask {
        call: call.as_str().unwrap_or_default().into(),
        tool: tool_name(tool.as_str()?).into(),
        input: detail(input),
        paths: ["file_path", "path", "pattern"].iter().filter_map(|field| input[*field].as_str().map(Into::into)).collect(),
        flagged: !hook,
        own: tool.as_str()?.starts_with(GATEWAY_TOOL),
        reviewed: true,
        ..Ask::default()
    });
    let hook_says = |decision: &str, reason: &str| {
        json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse", "permissionDecision": decision, "permissionDecisionReason": reason
        }})
    };
    Some(match (hook, decision) {
        (true, Decision::Pass) => json!({}),
        (true, Decision::Allow) => hook_says("allow", "Approved in Crewdy"),
        (true, Decision::Refuse) => hook_says("deny", REFUSED),
        (false, Decision::Refuse) => json!({"behavior": "deny", "message": REFUSED}),
        (false, _) => json!({"behavior": "allow", "updatedInput": input}),
    })
}

impl Harness for Claude {
    fn id(&self) -> &'static str {
        "claude"
    }

    fn name(&self) -> &'static str {
        "Claude Code"
    }

    fn check(&self) -> HarnessInfo {
        let Some(program) = process::find(PROGRAM) else {
            return info(self, MISSING, "Install Claude Code from claude.com/claude-code, then check again.", "");
        };
        let run = |args: &[&str]| {
            let mut command = process::command(&program);
            command.args(args);
            process::output(command)
        };
        let version = run(&["--version"]).map(|(_, text)| text.trim().to_string()).unwrap_or_default();
        let signed_in = run(&["auth", "status"]).is_some_and(|(ok, text)| {
            ok && serde_json::from_str::<Value>(text.trim()).map_or(true, |status| status["loggedIn"] != false)
        });
        if signed_in {
            info(self, READY, "", &version)
        } else {
            info(self, SIGNED_OUT, "Run claude in a terminal and sign in, then check again.", &version)
        }
    }

    fn run(&self, turn: &Turn, listen: &dyn Listen, stop: &Stop) -> Result<(), Halt> {
        let program = process::find(PROGRAM).ok_or("Claude Code is not on this computer. Install it from claude.com/claude-code.")?;
        let mut command = process::command(&program);
        command
            .args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"])
            .args(["--include-partial-messages", "--permission-prompt-tool", "stdio", "--permission-mode", "auto"])
            // The bot does not load the person's own settings, hooks, rules, servers, or commands.
            .args(["--setting-sources", "", "--strict-mcp-config", "--disable-slash-commands", "--tools", TOOLS])
            .args(["--append-system-prompt", turn.instructions]);
        if let Some(session) = turn.session {
            command.args(["--resume", session]);
        }
        let config = turn.gateway.map(ConfigFile::new).transpose()?;
        if let Some(config) = &config {
            command.arg("--mcp-config").arg(&config.0);
        }
        let mut agent = Agent::start(command, turn.folder)?;
        agent.send(&json!({"type": "control_request", "request_id": "start", "request": {
            "subtype": "initialize",
            "hooks": {"PreToolUse": [{"matcher": "", "hookCallbackIds": ["before"], "timeout": HOOK_SECONDS}]}
        }}))?;
        agent.send(&json!({
            "type": "user", "message": {"role": "user", "content": turn.prompt},
            "parent_tool_use_id": null, "session_id": ""
        }))?;
        let mut reader = Reader::default();
        loop {
            let message = match agent.next(stop) {
                Err(Halt::Failed(error)) => return Err(halt(&error)),
                other => other?,
            };
            if message["type"] == "control_request" {
                let id = &message["request_id"];
                let response = match answer(&message["request"], listen) {
                    Some(answer) => json!({"subtype": "success", "request_id": id, "response": answer}),
                    None => json!({"subtype": "error", "request_id": id, "error": "Crewdy does not support this"}),
                };
                agent.send(&json!({"type": "control_response", "response": response}))?;
                continue;
            }
            if reader.read(&message, listen)? {
                agent.finish();
                return Ok(());
            }
            if message["type"] == "user" && reader.open == 0 {
                stop.check()?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::tests::Log;

    #[test]
    fn a_turn_reads_as_text_tools_and_tokens() {
        let log = Log::new(Decision::Pass);
        let mut reader = Reader::default();
        let lines = [
            json!({"type": "system", "subtype": "init", "session_id": "s1", "model": "m1"}),
            json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "Hi"}}}),
            json!({"type": "stream_event", "parent_tool_use_id": "x", "event": {"type": "content_block_delta", "delta": {"text": "no"}}}),
            json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "ls"}}]}}),
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": [{"type": "text", "text": "a"}], "is_error": true}]}}),
        ];
        for line in &lines {
            assert!(!reader.read(line, &log).unwrap());
        }
        let done = json!({"type": "result", "usage": {"input_tokens": 1, "cache_read_input_tokens": 4, "output_tokens": 2}});
        assert!(reader.read(&done, &log).unwrap());
        assert_eq!(
            log.updates(),
            [
                Update::Session("s1".into()),
                Update::Model("m1".into()),
                Update::Text("Hi".into()),
                Update::Tool { id: "t1".into(), name: SHELL.into(), input: "ls".into() },
                Update::ToolEnd { id: "t1".into(), output: "a".into(), ok: false },
                Update::Tokens(Tokens { input: 5, output: 2 }),
            ]
        );
    }

    #[test]
    fn a_signed_out_agent_and_a_lost_session_are_told_apart() {
        let log = Log::new(Decision::Pass);
        let mut reader = Reader::default();
        let line = json!({"type": "assistant", "message": {"model": NO_MODEL, "content": [{"type": "text", "text": "Not logged in · Please run /login"}]}});
        reader.read(&line, &log).unwrap();
        let Err(Halt::Failed(error)) = reader.read(&json!({"type": "result", "is_error": true}), &log) else { panic!() };
        assert!(error.contains("signed out"), "{error}");
        let lost = json!({"type": "result", "is_error": true, "errors": ["No conversation found with session ID: x"]});
        assert_eq!(Reader::default().read(&lost, &log), Err(Halt::NoSession));
    }

    #[test]
    fn a_hook_passes_a_routine_action_and_stops_a_refused_one() {
        let hook = json!({"subtype": "hook_callback", "input": {"tool_name": "Bash", "tool_input": {"command": "rm a"}, "tool_use_id": "t1"}});
        assert_eq!(answer(&hook, &Log::new(Decision::Pass)).unwrap(), json!({}));
        let refused = answer(&hook, &Log::new(Decision::Refuse)).unwrap();
        assert_eq!(refused["hookSpecificOutput"]["permissionDecision"], "deny");
        let flagged = json!({"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "ls"}, "tool_use_id": "t1"});
        let log = Log::new(Decision::Allow);
        assert_eq!(answer(&flagged, &log).unwrap()["updatedInput"], json!({"command": "ls"}));
        assert!(log.asks()[0].flagged);
        assert_eq!(answer(&json!({"subtype": "other"}), &log), None);
    }
}
