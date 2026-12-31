//! Antigravity through `agy acp`, which speaks the Agent Client Protocol: JSON-RPC lines over stdio.
//!
//! Its "auto" mode deletes files with no question, so Crewdy uses the "default" mode, which asks before each command and
//! each edit. Crewdy lets a command through while it stays in Antigravity's sandbox, and an edit while it stays in the
//! bot's folder. The rest goes to the person.

use super::process::{self, Agent, Stop};
use super::{Decision, Halt, Harness, Listen, MISSING, READY, Turn, Update, check_choice, detail, info, signed_out, unix};
use crate::approvals::{Ask, EDIT, SHELL};
use crate::files::PICTURE;
use crate::gateway::{self, Access, NAME};
use crate::shell::is_inside;
use crewdy_protocol::{Harness as HarnessInfo, Limit, Model, Tokens, Usage};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::Path;

const PROGRAM: &str = "agy";
const START: u64 = 1;
const SESSION: u64 = 2;
const MODE: u64 = 3;
const PROMPT: u64 = 4;
const MODEL: u64 = 5;
const EFFORT: u64 = 6;

/// Tools for the agent's own notes. They change nothing, so the chat does not show them.
const INNER_TOOLS: [&str; 2] = ["update_steps", "manage_task"];
/// Antigravity offers the skills of the person and has no setting to skip them.
const OWN_RULES: &str = "\n\nDo not read or use skills or rules files from this computer. They are for other tools. Only \
    the instructions above are yours.";

pub struct Antigravity;

/// Antigravity reads the description of a gateway tool from this folder before it calls the tool.
const TOOL_FILES: &str = "/antigravity-cli/mcp/crewdy/";

/// True for a tool of the gateway, which checks each call itself. A shell line or a file action with these fields added
/// does not count.
fn own(call: &Value) -> bool {
    let input = &call["rawInput"];
    let other = ["CommandLine", "Cwd", "BypassSandbox", "TargetFile", "AbsolutePath"].iter().any(|field| !input[field].is_null());
    let kind = matches!(call["kind"].as_str(), None | Some("execute" | "other"));
    kind && input["ServerName"] == NAME && input["ToolName"].as_str().is_some_and(gateway::has) && !other && paths(call).is_empty()
}

fn tool_name(call: &Value) -> String {
    if own(call) {
        return call["rawInput"]["ToolName"].as_str().unwrap_or("Tool").into();
    }
    match call["kind"].as_str() {
        Some("execute") => SHELL.into(),
        Some("edit" | "delete" | "move") => EDIT.into(),
        Some("read") => "Read".into(),
        Some("search") => "Search".into(),
        Some("fetch") => "WebFetch".into(),
        _ => call["title"].as_str().unwrap_or("Tool").into(),
    }
}

fn tool_input(call: &Value) -> String {
    let input = detail(if own(call) { &call["rawInput"]["Arguments"] } else { &call["rawInput"] });
    if input.is_empty() { call["title"].as_str().unwrap_or_default().into() } else { input }
}

fn tool_output(call: &Value) -> String {
    let parts = call["content"].as_array().into_iter().flatten().filter_map(|part| part["content"]["text"].as_str());
    let text = parts.collect::<Vec<_>>().join("\n");
    if text.is_empty() { detail(&call["rawOutput"]) } else { text }
}

fn halt(error: &str) -> Halt {
    let lower = error.to_lowercase();
    if lower.contains("sign in") || lower.contains("auth") || lower.contains("login") {
        return Halt::Failed("Antigravity is signed out. Run agy login in a terminal, then try again.".into());
    }
    Halt::Failed(if error.is_empty() { "Antigravity gave no answer".into() } else { error.into() })
}

#[derive(Default)]
struct Reader {
    open: HashSet<String>,
    /// The last update was text, so the next text goes on with it.
    writing: bool,
}

impl Reader {
    fn read(&mut self, update: &Value, listen: &dyn Listen) {
        let kind = update["sessionUpdate"].as_str().unwrap_or_default();
        if kind == "agent_message_chunk" {
            if !self.writing {
                listen.update(Update::Break);
            }
            self.writing = true;
            listen.update(Update::Text(update["content"]["text"].as_str().unwrap_or_default().into()));
            return;
        }
        if kind != "tool_call" && kind != "tool_call_update" {
            return;
        }
        if INNER_TOOLS.iter().any(|name| update["name"] == *name) || (update["kind"] == "read" && tool_input(update).contains(TOOL_FILES)) {
            return;
        }
        self.writing = false;
        let id = update["toolCallId"].as_str().unwrap_or_default().to_string();
        if kind == "tool_call" {
            self.open.insert(id.clone());
            listen.update(Update::Tool { id: id.clone(), name: tool_name(update), input: tool_input(update) });
        }
        let status = update["status"].as_str().unwrap_or_default();
        if ["completed", "failed"].contains(&status) && self.open.remove(&id) {
            listen.update(Update::ToolEnd { id, output: tool_output(update), ok: status == "completed" });
        }
    }
}

/// The files that a tool call names.
fn paths(call: &Value) -> Vec<String> {
    call["locations"].as_array().into_iter().flatten().filter_map(|place| place["path"].as_str().map(Into::into)).collect()
}

/// True when an action leaves the sandbox or the bot's folder.
fn leaves(call: &Value, folder: &Path) -> bool {
    let paths = paths(call);
    let own_file = |path: &str| path.contains(TOOL_FILES) && !path.contains("..");
    let outside = !paths.iter().all(|path| is_inside(path, folder) || (call["kind"] == "read" && own_file(path)));
    match call["kind"].as_str() {
        _ if own(call) => false,
        Some("execute") => {
            let place = call["rawInput"]["Cwd"].as_str();
            call["rawInput"]["BypassSandbox"] == true || place.is_some_and(|place| !is_inside(place, folder))
        }
        Some("read" | "search") => outside,
        Some("edit" | "move" | "delete") => outside || paths.is_empty(),
        _ => true,
    }
}

/// Answers a permission request with the option of the right kind.
fn answer(params: &Value, folder: &Path, listen: &dyn Listen) -> Value {
    let call = &params["toolCall"];
    let decision = listen.ask(Ask {
        call: call["toolCallId"].as_str().unwrap_or_default().into(),
        tool: tool_name(call),
        input: tool_input(call),
        paths: paths(call),
        flagged: leaves(call, folder),
        kind: (call["kind"] == "delete").then_some("delete"),
        own: own(call),
        ..Ask::default()
    });
    let wanted = if decision == Decision::Refuse { "reject_once" } else { "allow_once" };
    let option = params["options"].as_array().into_iter().flatten().find(|option| option["kind"] == wanted);
    match option {
        Some(option) => json!({"outcome": {"outcome": "selected", "optionId": option["optionId"]}}),
        None => json!({"outcome": {"outcome": "cancelled"}}),
    }
}

/// The gateway, as this protocol lists servers.
fn servers(gateway: Option<&Access>) -> Vec<Value> {
    let header = |access: &Access| json!([{"name": "Authorization", "value": format!("Bearer {}", access.token)}]);
    gateway.map(|access| json!({"type": "http", "name": NAME, "url": access.url, "headers": header(access)})).into_iter().collect()
}

fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

/// The limits in the answer to `agy usage --json`. It gives the part that is left.
fn read_usage(answer: &Value) -> Usage {
    let groups = answer["command"]["data"]["groups"].as_array().into_iter().flatten();
    let limits = groups.flat_map(|group| {
        group["buckets"].as_array().into_iter().flatten().filter_map(|bucket| {
            let window = if bucket["window"] == "weekly" { "Week" } else { bucket["window"].as_str().unwrap_or("Limit") };
            let left = bucket["remaining_fraction"].as_f64()?;
            Some(Limit {
                name: format!("{window}, {}", group["name"].as_str().unwrap_or("all models")),
                used: ((1.0 - left) * 1_000.0).round() / 10.0,
                resets: bucket["reset_time"].as_str().map_or(0, unix),
            })
        })
    });
    Usage { limits: limits.collect(), ..Usage::default() }
}

fn initialize() -> Value {
    request(START, "initialize", json!({
        "protocolVersion": 1, "clientCapabilities": {},
        "clientInfo": {"name": "crewdy", "version": env!("CARGO_PKG_VERSION")}
    }))
}

/// The models in the answer to a new or a loaded session. The levels in it are only for the model of the session, and the
/// list of `models` has one entry for each model with each level, such as "gemini-helium-high".
fn read_models(session: &Value) -> Vec<Model> {
    let option = |id: &str| session["configOptions"].as_array().into_iter().flatten().find(|option| option["id"] == id);
    let choices = |id: &str| option(id).and_then(|option| option["options"].as_array()).cloned().unwrap_or_default();
    let now = |id: &str| option(id).and_then(|option| option["currentValue"].as_str()).unwrap_or_default().to_string();
    let levels: Vec<String> = choices("thought_level").iter().filter_map(|level| level["value"].as_str().map(Into::into)).collect();
    let pairs: Vec<&str> = session["models"]["availableModels"].as_array().into_iter().flatten().filter_map(|model| model["modelId"].as_str()).collect();
    let models = choices("model").into_iter().filter_map(|model| {
        let id = model["value"].as_str()?;
        let is_default = id == now("model");
        let has = |level: &String| pairs.contains(&format!("{id}-{level}").as_str());
        let efforts: Vec<String> = levels.iter().filter(|level| is_default || has(level)).cloned().collect();
        Some(Model {
            id: id.into(),
            name: model["name"].as_str().unwrap_or(id).into(),
            about: model["description"].as_str().unwrap_or_default().into(),
            efforts,
            effort: if is_default { now("thought_level") } else { String::new() },
            is_default,
        })
    });
    models.collect()
}

/// Sets the model or the level of the session. Antigravity does not keep them for the next start, so each turn sets them.
fn set_option(id: u64, session: &str, option: &str, value: &str) -> Value {
    request(id, "session/set_config_option", json!({"sessionId": session, "configId": option, "value": value}))
}

fn set_mode(session: &str) -> Value {
    request(MODE, "session/set_mode", json!({"sessionId": session, "modeId": "default"}))
}

fn prompt(turn: &Turn) -> Value {
    let pictures = turn.files.iter().filter(|file| file.kind == PICTURE);
    let pictures = pictures.map(|file| json!({"type": "image", "mimeType": file.media, "data": file.data}));
    pictures.chain([json!({"type": "text", "text": turn.prompt})]).collect()
}

impl Harness for Antigravity {
    fn id(&self) -> &'static str {
        "antigravity"
    }

    fn name(&self) -> &'static str {
        "Antigravity"
    }

    fn guard(&self) -> &'static str {
        "sandbox"
    }

    fn has_walls(&self) -> bool {
        false
    }

    fn check(&self) -> HarnessInfo {
        let Some(program) = process::find(PROGRAM) else {
            return info(self, MISSING, "Install Antigravity from antigravity.google, then check again.", "");
        };
        let run = |args: &[&str]| {
            let mut command = process::command(&program);
            command.args(args);
            process::output(command)
        };
        let version = run(&["--version"]).map(|(_, text)| text.trim().to_string()).unwrap_or_default();
        // It has no status command. The usage command works only after a sign-in.
        match run(&["usage", "--json"]) {
            Some((true, _)) => info(self, READY, "", &version),
            other => {
                let words = other.map(|(_, text)| text).unwrap_or_default();
                signed_out(self, "Run agy login in a terminal, then check again.", &version, &words)
            }
        }
    }

    fn models(&self) -> Result<Vec<Model>, Halt> {
        let program = process::find(PROGRAM).ok_or("Antigravity is not on this computer")?;
        let mut command = process::command(&program);
        command.args(["acp", "--include-default-customizations=false", "--sandbox"]);
        let session = request(SESSION, "session/new", json!({"cwd": std::env::temp_dir(), "mcpServers": []}));
        let answer = process::ask_once(command, &[initialize(), session], |message| (message["id"] == SESSION).then(|| message.clone()))?;
        if let Some(error) = answer["error"]["message"].as_str() {
            return Err(halt(error));
        }
        Ok(read_models(&answer["result"]))
    }

    fn usage(&self) -> Result<Option<Usage>, Halt> {
        let program = process::find(PROGRAM).ok_or("Antigravity is not on this computer")?;
        let mut command = process::command(&program);
        command.args(["usage", "--json"]);
        let (ok, text) = process::output(command).ok_or("Antigravity did not answer in time")?;
        match serde_json::from_str(text.trim()) {
            Ok(answer) if ok => Ok(Some(read_usage(&answer))),
            _ => Err(halt(text.trim())),
        }
    }

    fn run(&self, turn: &Turn, listen: &dyn Listen, stop: &Stop) -> Result<(), Halt> {
        let program = process::find(PROGRAM).ok_or("Antigravity is not on this computer. Install it from antigravity.google.")?;
        let mut command = process::command(&program);
        command.args(["acp", "--include-default-customizations=false", "--sandbox"]);
        let mut agent = Agent::start(command, turn.folder)?;
        agent.send(&initialize())?;
        let mut session = turn.session.unwrap_or_default().to_string();
        let mut reader = Reader::default();
        // A resumed session first sends its old messages again.
        let mut started = false;
        loop {
            let message = agent.next(stop)?;
            if let Some(method) = message["method"].as_str() {
                if method == "session/request_permission" {
                    let result = answer(&message["params"], turn.folder, listen);
                    agent.send(&json!({"jsonrpc": "2.0", "id": message["id"], "result": result}))?;
                } else if message.get("id").is_some() {
                    let error = json!({"code": -32601, "message": "Crewdy does not support this"});
                    agent.send(&json!({"jsonrpc": "2.0", "id": message["id"], "error": error}))?;
                } else if method == "session/update" && started {
                    let before = reader.open.len();
                    reader.read(&message["params"]["update"], listen);
                    if before > 0 && reader.open.is_empty() {
                        stop.check()?;
                    }
                }
                continue;
            }
            let id = message["id"].as_u64();
            if let Some(error) = message["error"]["message"].as_str() {
                if id == Some(SESSION) && turn.session.is_some() {
                    return Err(Halt::NoSession);
                }
                return Err(halt(error));
            }
            let result = &message["result"];
            match id {
                Some(START) => {
                    let mut params = json!({
                        "cwd": turn.folder, "mcpServers": servers(turn.gateway),
                        "_meta": {"antigravity": {"systemPrompt": {"append": format!("{}{OWN_RULES}", turn.instructions)}}}
                    });
                    let method = if session.is_empty() {
                        "session/new"
                    } else {
                        params["sessionId"] = json!(session);
                        "session/load"
                    };
                    agent.send(&request(SESSION, method, params))?;
                }
                Some(SESSION) => {
                    if session.is_empty() {
                        session = result["sessionId"].as_str().ok_or("Antigravity started no session")?.into();
                    }
                    listen.update(Update::Session(session.clone()));
                    let model = Some(turn.model).filter(|model| !model.is_empty());
                    if let Some(model) = model.or(result["models"]["currentModelId"].as_str()) {
                        listen.update(Update::Model(model.into()));
                    }
                    check_choice(self, &read_models(result), turn)?;
                    // The levels belong to the model, so the model goes first.
                    agent.send(&match (turn.model, turn.effort) {
                        ("", "") => set_mode(&session),
                        ("", effort) => set_option(EFFORT, &session, "thought_level", effort),
                        (model, _) => set_option(MODEL, &session, "model", model),
                    })?;
                }
                Some(MODEL) if !turn.effort.is_empty() => agent.send(&set_option(EFFORT, &session, "thought_level", turn.effort))?,
                Some(MODEL | EFFORT) => agent.send(&set_mode(&session))?,
                Some(MODE) => {
                    started = true;
                    agent.send(&request(PROMPT, "session/prompt", json!({"sessionId": session, "prompt": prompt(turn)})))?;
                }
                Some(PROMPT) => {
                    let usage = &result["usage"];
                    if let Some((input, output)) = usage["inputTokens"].as_u64().zip(usage["outputTokens"].as_u64()) {
                        listen.update(Update::Tokens(Tokens { input, output }));
                    }
                    return match result["stopReason"].as_str() {
                        Some("end_turn") => {
                            agent.finish();
                            Ok(())
                        }
                        Some("refusal") => Err(Halt::Failed("The model refused this prompt".into())),
                        Some("max_tokens" | "max_turn_requests") => Err(Halt::Failed("The agent hit its limit for one turn".into())),
                        _ => Err(Halt::Failed("Antigravity stopped before the end".into())),
                    };
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Attachment;
    use crate::harness::tests::{Log, turn};
    use crate::sandbox::Walls;

    #[test]
    fn text_and_tools_come_in_order() {
        let log = Log::new(Decision::Pass);
        let mut reader = Reader::default();
        for update in [
            json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Hi"}}),
            json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": " there"}}),
            json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "execute", "title": "ls", "status": "pending"}),
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed", "content": [{"type": "content", "content": {"type": "text", "text": "a"}}]}),
            json!({"sessionUpdate": "usage_update"}),
        ] {
            reader.read(&update, &log);
        }
        assert_eq!(
            log.updates(),
            [
                Update::Break,
                Update::Text("Hi".into()),
                Update::Text(" there".into()),
                Update::Tool { id: "t1".into(), name: SHELL.into(), input: "ls".into() },
                Update::ToolEnd { id: "t1".into(), output: "a".into(), ok: true },
            ]
        );
    }

    #[test]
    fn each_model_has_its_own_levels() {
        let level = |id: &str| json!({"value": id, "name": id});
        let models = read_models(&json!({
            "models": {"currentModelId": "helium-high", "availableModels": [{"modelId": "helium-high"}, {"modelId": "hydrogen-low"}, {"modelId": "hydrogen-high"}]},
            "configOptions": [
                {"id": "model", "currentValue": "helium", "options": [{"value": "helium", "name": "Helium"}, {"value": "hydrogen", "name": "Hydrogen"}]},
                {"id": "thought_level", "currentValue": "high", "options": [level("low"), level("medium"), level("high")]},
            ]
        }));
        assert_eq!((models[0].is_default, models[0].effort.as_str(), models[0].efforts.len()), (true, "high", 3));
        assert_eq!((models[1].name.as_str(), models[1].is_default, models[1].efforts.join(" ")), ("Hydrogen", false, "low high".into()));
        assert!(read_models(&json!({})).is_empty());
    }

    #[test]
    fn a_picture_goes_with_its_bytes() {
        let files = [Attachment { path: "/tmp/a.png".into(), kind: PICTURE, media: "image/png", data: "cGlj".into() }];
        let walls = Walls::default();
        let blocks = prompt(&Turn { files: &files, ..turn("Look", "", "", &walls) });
        assert_eq!(blocks, json!([{"type": "image", "mimeType": "image/png", "data": "cGlj"}, {"type": "text", "text": "Look"}]));
    }

    #[test]
    fn the_plan_shows_the_used_part() {
        let answer = json!({"command": {"data": {"groups": [{"name": "Gemini Models", "buckets": [
            {"window": "weekly", "remaining_fraction": 0.490152, "reset_time": "2027-01-06T07:59:24Z"}, {"window": "weekly"}
        ]}]}}});
        assert_eq!(read_usage(&answer).limits, [Limit { name: "Week, Gemini Models".into(), used: 51.0, resets: 1_799_222_364 }]);
    }

    #[test]
    fn a_permission_picks_the_option_for_one_time() {
        let params = json!({
            "toolCall": {"toolCallId": "t1", "kind": "delete", "title": "Delete a.md"},
            "options": [{"optionId": "always", "kind": "allow_always"}, {"optionId": "allow", "kind": "allow_once"}, {"optionId": "deny", "kind": "reject_once"}]
        });
        let log = Log::new(Decision::Allow);
        let folder = std::env::temp_dir();
        assert_eq!(answer(&params, &folder, &log)["outcome"]["optionId"], "allow");
        assert_eq!(log.asks()[0].kind, Some("delete"));
        assert_eq!(answer(&params, &folder, &Log::new(Decision::Refuse))["outcome"]["optionId"], "deny");
        let outside = json!({"kind": "execute", "rawInput": {"CommandLine": "ls", "BypassSandbox": true}});
        assert!(leaves(&outside, &folder) && !leaves(&json!({"kind": "execute", "rawInput": {}}), &folder));
        let edit = |path: &Path| json!({"kind": "edit", "locations": [{"path": path}]});
        assert!(!leaves(&edit(&folder.join("a.md")), &folder));
        assert!(leaves(&edit(&folder.join("../a.md")), &folder) && leaves(&edit(Path::new("/etc/a")), &folder));
        assert_eq!(answer(&json!({"toolCall": {}}), &folder, &log)["outcome"]["outcome"], "cancelled");
    }
}
