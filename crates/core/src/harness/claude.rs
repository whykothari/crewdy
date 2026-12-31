//! Claude Code through `claude -p` with JSON lines in and out, the mode that Anthropic's Agent SDK uses.
//!
//! Claude Code reviews each action itself ("auto"). Before that review it calls the hook that Crewdy adds, so Crewdy
//! sees every tool call and can stop a sensitive one. An action that the review flags comes as `can_use_tool`.

use super::process::{self, Agent, Stop};
use super::{Decision, Halt, Harness, Listen, MISSING, READY, Turn, Update, check_choice, detail, info, signed_out, unix};
use crate::approvals::{AWAY_SECONDS, Ask, EDIT, SHELL};
use crate::files::PICTURE;
use crate::gateway::{Access, NAME};
use crate::sandbox::Walls;
use crewdy_protocol::{Harness as HarnessInfo, Limit, Model, Tokens, Usage};
use serde_json::{Value, json};
use std::path::PathBuf;

const PROGRAM: &str = "claude";
/// Tools for work in the bot's folder and on the web. The rest, such as messages to other agents, stay off.
const TOOLS: &str = "Bash,Edit,Read,Write,Glob,Grep,WebFetch,WebSearch";
/// The hook waits as long as an approval, and a little more.
const HOOK_SECONDS: u64 = AWAY_SECONDS + 60;
const REFUSED: &str = "The person refused this action. Do not try it another way. Say what you could not do.";
/// Claude Code puts this in place of a model name when a line comes from the program itself.
const NO_MODEL: &str = "<synthetic>";
/// The name of "no choice" in the list of models and in `--model`.
const DEFAULT_MODEL: &str = "default";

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
fn answer(request: &Value, walls: &Walls, listen: &dyn Listen) -> Option<Value> {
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
    // The pattern of a text search is not a path.
    let places: &[&str] = if tool == "Glob" { &["path", "pattern"] } else { &["file_path", "path"] };
    // A command can ask for sites that its sandbox closes.
    let sites: Vec<&str> = input["allowed_domains"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|site| !walls.reaches(site)).collect();
    let connects = if sites.is_empty() { String::new() } else { format!("\n(connects to {})", sites.join(", ")) };
    // Some commands do not work in the sandbox. Claude Code can ask for one to run outside it, and only the person allows it.
    let outside = input["dangerouslyDisableSandbox"] == true;
    let decision = listen.ask(Ask {
        call: call.as_str().unwrap_or_default().into(),
        tool: tool_name(tool.as_str()?).into(),
        input: detail(input) + &connects,
        paths: places.iter().filter_map(|field| input[*field].as_str().map(Into::into)).collect(),
        flagged: !hook || !sites.is_empty() || outside,
        own: tool.as_str()?.starts_with(GATEWAY_TOOL),
        reviewed: !outside,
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

/// The limits in the answer to `get_usage`. A plan without one of the limits has none there.
fn read_usage(answer: &Value) -> Usage {
    let limits = answer["rate_limits"]["limits"].as_array().into_iter().flatten().filter_map(|limit| {
        let model = limit["scope"]["model"]["display_name"].as_str();
        let name = match limit["group"].as_str()? {
            "session" => "5 hours",
            "weekly" => "Week",
            other => other,
        };
        Some(Limit {
            name: model.map_or_else(|| name.into(), |model| format!("{name}, {model}")),
            used: limit["percent"].as_f64()?,
            resets: limit["resets_at"].as_str().map_or(0, unix),
        })
    });
    Usage { plan: answer["subscription_type"].as_str().unwrap_or_default().into(), limits: limits.collect(), ..Usage::default() }
}

/// The models in the answer to `initialize`. Its entry "default" only stands for no choice, so it has no ID here.
fn read_models(answer: &Value) -> Vec<Model> {
    let models = answer["models"].as_array().into_iter().flatten().filter_map(|model| {
        let id = model["value"].as_str()?;
        let text = |field: &str| model[field].as_str().unwrap_or_default().to_string();
        let efforts = model["supportedEffortLevels"].as_array().into_iter().flatten().filter_map(|effort| effort.as_str().map(Into::into));
        Some(Model {
            id: if id == DEFAULT_MODEL { String::new() } else { id.into() },
            name: text("displayName"),
            about: text("description"),
            efforts: efforts.collect(),
            effort: String::new(),
            is_default: id == DEFAULT_MODEL,
        })
    });
    models.collect()
}

/// The prompt of a turn. The pictures and PDFs go in front of the text, as Anthropic recommends.
fn user_message(turn: &Turn) -> Value {
    let files = turn.files.iter().map(|file| {
        let kind = if file.kind == PICTURE { "image" } else { "document" };
        json!({"type": kind, "source": {"type": "base64", "media_type": file.media, "data": file.data}})
    });
    let content: Vec<Value> = files.chain([json!({"type": "text", "text": turn.prompt})]).collect();
    json!({"type": "user", "message": {"role": "user", "content": content}, "parent_tool_use_id": null, "session_id": ""})
}

/// The command for a question to the program that is no turn of a bot.
fn question(program: &std::path::Path) -> std::process::Command {
    let mut command = process::command(program);
    command
        .args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--no-session-persistence"])
        .args(["--setting-sources", "", "--strict-mcp-config", "--disable-slash-commands", "--tools", ""]);
    command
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
        let (ok, text) = run(&["auth", "status"]).unwrap_or_default();
        let status = serde_json::from_str::<Value>(text.trim());
        if ok && status.as_ref().map_or(true, |status| status["loggedIn"] != false) {
            return info(self, READY, "", &version);
        }
        let words = if status.is_ok() { "claude auth status says: loggedIn is false" } else { &text };
        signed_out(self, "Run claude in a terminal and sign in, then check again.", &version, words)
    }

    fn reads_pdfs(&self) -> bool {
        true
    }

    fn models(&self) -> Result<Vec<Model>, Halt> {
        let program = process::find(PROGRAM).ok_or("Claude Code is not on this computer")?;
        let start = json!({"type": "control_request", "request_id": "start", "request": {"subtype": "initialize"}});
        let answer = process::ask_once(question(&program), &[start], |message| {
            (message["response"]["request_id"] == "start").then(|| message["response"]["response"].clone())
        })?;
        Ok(read_models(&answer))
    }

    /// Asks for the limits of the plan, with no prompt, so it uses nothing of the plan.
    fn usage(&self) -> Result<Option<Usage>, Halt> {
        let program = process::find(PROGRAM).ok_or("Claude Code is not on this computer")?;
        let result = process::ask_once(question(&program), &[
            json!({"type": "control_request", "request_id": "start", "request": {"subtype": "initialize"}}),
            json!({"type": "control_request", "request_id": "usage", "request": {"subtype": "get_usage", "skip_behaviors": true}}),
        ], |message| (message["response"]["request_id"] == "usage").then(|| message["response"].clone()))?;
        if let Some(error) = result["error"].as_str() {
            return Err(halt(error));
        }
        Ok(Some(read_usage(&result["response"])))
    }

    fn run(&self, turn: &Turn, listen: &dyn Listen, stop: &Stop) -> Result<(), Halt> {
        let program = process::find(PROGRAM).ok_or("Claude Code is not on this computer. Install it from claude.com/claude-code.")?;
        let mut command = process::command(&program);
        command
            .args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"])
            .args(["--include-partial-messages", "--permission-prompt-tool", "stdio", "--permission-mode", "auto"])
            // The bot does not load the person's own settings, hooks, rules, servers, or commands.
            .args(["--setting-sources", "", "--strict-mcp-config", "--disable-slash-commands", "--tools", TOOLS])
            .args(["--append-system-prompt", turn.instructions, "--settings", &turn.walls.for_claude(turn.folder).to_string()]);
        command.envs(turn.walls.names(turn.folder));
        if let Some(session) = turn.session {
            command.args(["--resume", session]);
        }
        // A resumed session keeps its old model, so the default needs its name there.
        if !turn.model.is_empty() || turn.session.is_some() {
            command.args(["--model", if turn.model.is_empty() { DEFAULT_MODEL } else { turn.model }]);
        }
        if !turn.effort.is_empty() {
            command.args(["--effort", turn.effort]);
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
        let mut reader = Reader::default();
        loop {
            let message = match agent.next(stop) {
                Err(Halt::Failed(error)) => return Err(halt(&error)),
                other => other?,
            };
            if message["type"] == "control_request" {
                let id = &message["request_id"];
                let response = match answer(&message["request"], turn.walls, listen) {
                    Some(answer) => json!({"subtype": "success", "request_id": id, "response": answer}),
                    None => json!({"subtype": "error", "request_id": id, "error": "Crewdy does not support this"}),
                };
                agent.send(&json!({"type": "control_response", "response": response}))?;
                continue;
            }
            // The prompt waits for the list of models. Claude Code takes an effort that it does not know with no error.
            if message["type"] == "control_response" && message["response"]["request_id"] == "start" {
                check_choice(self, &read_models(&message["response"]["response"]), turn)?;
                agent.send(&user_message(turn))?;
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
    use crate::harness::Attachment;
    use crate::harness::tests::{Log, turn};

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
    fn a_picture_and_a_pdf_go_in_front_of_the_text() {
        let file = |kind, media, data: &str| Attachment { path: "/tmp/a".into(), kind, media, data: data.into() };
        let files = [file(PICTURE, "image/png", "cGlj"), file(crate::files::PDF, "application/pdf", "cGRm")];
        let walls = Walls::default();
        let message = user_message(&Turn { files: &files, ..turn("Look", "", "", &walls) });
        assert_eq!(message["message"]["content"], json!([
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "cGlj"}},
            {"type": "document", "source": {"type": "base64", "media_type": "application/pdf", "data": "cGRm"}},
            {"type": "text", "text": "Look"},
        ]));
    }

    #[test]
    fn the_list_of_models_has_its_default_with_no_id() {
        let models = read_models(&json!({"models": [
            {"value": "default", "displayName": "Default (recommended)", "description": "Opus", "supportedEffortLevels": ["low", "high"]},
            {"value": "haiku", "displayName": "Haiku", "description": "Fastest"},
        ]}));
        assert_eq!((models[0].id.as_str(), models[0].is_default, models[0].efforts.len()), ("", true, 2));
        assert_eq!((models[1].id.as_str(), models[1].name.as_str(), models[1].efforts.is_empty()), ("haiku", "Haiku", true));
        assert!(read_models(&json!({})).is_empty());
    }

    #[test]
    fn the_plan_shows_only_what_the_provider_reports() {
        let answer = json!({"subscription_type": "max", "rate_limits": {"limits": [
            {"group": "weekly", "percent": 59, "resets_at": "2027-01-02T11:00:00+00:00", "scope": null},
            {"group": "weekly", "percent": 65, "resets_at": null, "scope": {"model": {"display_name": "Fable"}}},
            {"group": "session", "percent": null}
        ]}});
        let usage = read_usage(&answer);
        assert_eq!(usage.plan, "max");
        assert_eq!(usage.limits, [
            Limit { name: "Week".into(), used: 59.0, resets: 1_798_887_600 },
            Limit { name: "Week, Fable".into(), used: 65.0, resets: 0 },
        ]);
        assert!(read_usage(&json!({"rate_limits": null})).limits.is_empty());
    }

    #[test]
    fn a_command_that_wants_a_closed_site_asks() {
        let hook = |sites: Value| json!({"subtype": "hook_callback", "input": {"tool_name": "Bash", "tool_input": {"command": "curl x", "allowed_domains": sites}}});
        let walls = Walls { sites: vec!["docs.rs".into()], ..Walls::default() };
        let log = Log::new(Decision::Pass);
        answer(&hook(json!(["docs.rs"])), &walls, &log);
        answer(&hook(json!(["docs.rs", "evil.example"])), &walls, &log);
        let asks = log.asks();
        assert_eq!((asks[0].flagged, asks[0].input.as_str()), (false, "curl x"));
        assert_eq!((asks[1].flagged, asks[1].input.as_str()), (true, "curl x\n(connects to evil.example)"));
        let git = json!({"subtype": "hook_callback", "input": {"tool_name": "Bash", "tool_input": {"command": "git init", "dangerouslyDisableSandbox": true}}});
        answer(&git, &walls, &log);
        assert_eq!((log.asks()[2].flagged, log.asks()[2].reviewed), (true, false));
        let search = json!({"subtype": "hook_callback", "input": {"tool_name": "Grep", "tool_input": {"pattern": "/api/v1", "path": "src"}}});
        answer(&search, &walls, &log);
        assert_eq!(log.asks()[3].paths, ["src"]);
    }

    #[test]
    fn a_hook_passes_a_routine_action_and_stops_a_refused_one() {
        let hook = json!({"subtype": "hook_callback", "input": {"tool_name": "Bash", "tool_input": {"command": "rm a"}, "tool_use_id": "t1"}});
        assert_eq!(answer(&hook, &Walls::default(), &Log::new(Decision::Pass)).unwrap(), json!({}));
        let refused = answer(&hook, &Walls::default(), &Log::new(Decision::Refuse)).unwrap();
        assert_eq!(refused["hookSpecificOutput"]["permissionDecision"], "deny");
        let flagged = json!({"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "ls"}, "tool_use_id": "t1"});
        let log = Log::new(Decision::Allow);
        assert_eq!(answer(&flagged, &Walls::default(), &log).unwrap()["updatedInput"], json!({"command": "ls"}));
        assert!(log.asks()[0].flagged);
        assert_eq!(answer(&json!({"subtype": "other"}), &Walls::default(), &log), None);
    }
}
