//! Crewdy as a client of an app: one MCP server on the web, or one that runs on this computer. It knows only what
//! Crewdy needs from the protocol: the start, the list of tools, and a call.

use crate::gateway::PROTOCOL;
use crate::harness::{Agent, Stop};
use crate::web::{self, Request};
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

const START_LIMIT: Duration = Duration::from_secs(60);
const CALL_LIMIT: Duration = Duration::from_secs(5 * 60);
const PAGES: usize = 20;
const TOOLS: usize = 300;
const NO_METHOD: i32 = -32601;
/// Each turn sends the schema of every tool to the agent, so one app must not fill the prompt.
const SCHEMA_LIMIT: usize = 50_000;
/// The wait for a server that hears that nobody needs its answer.
const GOODBYE: Duration = Duration::from_secs(5);
/// How often a call looks at its `Stop`.
const TICK: Duration = Duration::from_millis(100);
/// Why a call has no answer after the turn ended.
pub const STOPPED: &str = "The turn ended before the answer of the app";
/// The longest result that a bot gets.
const RESULT_LIMIT: usize = 40_000;

/// Why a request to an app has no answer.
#[derive(Debug)]
pub enum Error {
    /// The person must sign in. The text is the server's `WWW-Authenticate` header.
    SignIn(String),
    /// The app did not get the request, because its session or its program ended. The same request can go again.
    Gone,
    Failed(String),
}

impl<E: std::fmt::Display> From<E> for Error {
    fn from(error: E) -> Self {
        Self::Failed(error.to_string())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub schema: Value,
    /// The app says that the tool changes nothing.
    pub reads: bool,
}

enum Link {
    Web { url: String, headers: Vec<(String, String)>, session: Option<String> },
    Local(Agent),
}

pub struct Client {
    link: Link,
    last: u64,
    version: Option<String>,
}

/// The message in a text that answers the request `id`. Some servers answer with a list.
fn answer_in(text: &str, id: u64) -> Option<Value> {
    let is_it = |message: &Value| message["id"] == id && message.get("method").is_none();
    match serde_json::from_str(text).ok()? {
        Value::Array(all) => all.into_iter().find(is_it),
        one => Some(one).filter(is_it),
    }
}

/// The result of a call as text for the bot, and whether the call worked.
fn read_result(result: &Value) -> (String, bool) {
    let part = |part: &Value| match part["type"].as_str().unwrap_or_default() {
        "text" => part["text"].as_str().unwrap_or_default().to_string(),
        "resource" => part["resource"]["text"].as_str().map_or_else(|| "[A file that Crewdy left out]".into(), Into::into),
        "resource_link" => format!("[{}]", part["uri"].as_str().unwrap_or("a link")),
        kind => format!("[{kind} that Crewdy left out]"),
    };
    let mut text = result["content"].as_array().into_iter().flatten().map(part).collect::<Vec<_>>().join("\n");
    if text.is_empty() && !result["structuredContent"].is_null() {
        text = result["structuredContent"].to_string();
    }
    if let Some((cut, _)) = text.char_indices().nth(RESULT_LIMIT) {
        text.truncate(cut);
        text += "\n[Crewdy cut the rest]";
    }
    (text, result["isError"] != true)
}

impl Client {
    pub fn web(url: &str, headers: Vec<(String, String)>) -> Result<Self, Error> {
        Self::start(Link::Web { url: url.into(), headers, session: None })
    }

    pub fn local(command: Command, folder: &Path) -> Result<Self, Error> {
        Self::start(Link::Local(Agent::start(command, folder).map_err(|halt| Error::Failed(halt.reason()))?))
    }

    fn start(link: Link) -> Result<Self, Error> {
        let mut client = Self { link, last: 0, version: None };
        let hello = json!({
            "protocolVersion": PROTOCOL,
            "capabilities": {},
            "clientInfo": {"name": "Crewdy", "version": env!("CARGO_PKG_VERSION")}
        });
        let answer = match client.request("initialize", &hello, START_LIMIT, &Stop::default()) {
            // Nothing ran before, so an app that ends here is broken.
            Err(Error::Gone) => return Err(Error::Failed("The app ended when it started".into())),
            other => other?,
        };
        client.version = answer["protocolVersion"].as_str().map(Into::into);
        client.notify("notifications/initialized")?;
        Ok(client)
    }

    fn notify(&mut self, method: &str) -> Result<(), Error> {
        let message = json!({"jsonrpc": "2.0", "method": method});
        match &mut self.link {
            Link::Local(agent) => agent.send(&message).map_err(|_| Error::Gone),
            Link::Web { .. } => self.post(&message, None, START_LIMIT, None).map(drop),
        }
    }

    /// Sends one message to a server on the web. With an `id`, it returns the answer to it.
    fn post(&mut self, message: &Value, id: Option<u64>, limit: Duration, stop: Option<&Stop>) -> Result<Value, Error> {
        let Link::Web { url, headers, session } = &mut self.link else {
            return Err(Error::Gone);
        };
        let mut headers = headers.clone();
        headers.push(("Content-Type".into(), "application/json".into()));
        headers.push(("Accept".into(), "application/json, text/event-stream".into()));
        headers.extend(session.iter().map(|id| ("Mcp-Session-Id".into(), id.clone())));
        headers.extend(self.version.iter().map(|version| ("MCP-Protocol-Version".into(), version.clone())));
        let request = Request { url, headers, body: Some(message.to_string()), seconds: limit.as_secs(), public: false, stop };
        let response = web::send(&request, &mut |event| id.is_some_and(|id| answer_in(event, id).is_some()))?;
        if let Some(id) = response.header("mcp-session-id") {
            *session = Some(id.into());
        }
        match response.status {
            200..=299 => {}
            401 => return Err(Error::SignIn(response.header("www-authenticate").unwrap_or_default().into())),
            404 if session.is_some() => return Err(Error::Gone),
            300..=399 => return Err("The app moved to another address".into()),
            status => return Err(format!("The app answered with error {status}").into()),
        }
        let Some(id) = id else {
            return Ok(Value::Null);
        };
        Ok(answer_in(&response.body, id).ok_or("The app gave an answer that Crewdy cannot read")?)
    }

    fn request(&mut self, method: &str, params: &Value, limit: Duration, stop: &Stop) -> Result<Value, Error> {
        self.last += 1;
        let id = self.last;
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let answer = match &mut self.link {
            Link::Web { .. } => {
                let answer = self.post(&message, Some(id), limit, Some(stop));
                if answer.is_err() && stop.is_stopped() {
                    // A closed connection alone does not tell the server to end its work.
                    let cancel = json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": id, "reason": STOPPED}});
                    let _ = self.post(&cancel, None, GOODBYE, None);
                }
                answer?
            }
            Link::Local(agent) => {
                agent.send(&message).map_err(|_| Error::Gone)?;
                wait_for(agent, id, limit, stop)?
            }
        };
        if let Some(error) = answer.get("error") {
            return Err(error["message"].as_str().unwrap_or("The app gave an error with no reason").into());
        }
        Ok(answer["result"].clone())
    }

    pub fn tools(&mut self) -> Result<Vec<Tool>, Error> {
        let (mut tools, mut params) = (Vec::new(), json!({}));
        for _ in 0..PAGES {
            let page = self.request("tools/list", &params, START_LIMIT, &Stop::default())?;
            for tool in page["tools"].as_array().into_iter().flatten() {
                let text = |name: &str| tool[name].as_str().unwrap_or_default().to_string();
                let schema = Some(&tool["inputSchema"]).filter(|schema| schema.is_object() && schema.to_string().len() <= SCHEMA_LIMIT);
                tools.push(Tool {
                    name: text("name"),
                    description: text("description"),
                    schema: schema.cloned().unwrap_or_else(|| json!({"type": "object"})),
                    reads: tool["annotations"]["readOnlyHint"] == true,
                });
            }
            let Some(next) = page["nextCursor"].as_str().filter(|_| tools.len() < TOOLS) else { break };
            params = json!({"cursor": next});
        }
        tools.retain(|tool| !tool.name.is_empty());
        tools.truncate(TOOLS);
        Ok(tools)
    }

    /// Calls a tool. Returns its text, and whether it worked.
    pub fn call(&mut self, tool: &str, input: &Value, stop: &Stop) -> Result<(String, bool), Error> {
        let input = if input.is_null() { &json!({}) } else { input };
        Ok(read_result(&self.request("tools/call", &json!({"name": tool, "arguments": input}), CALL_LIMIT, stop)?))
    }
}

/// Reads the messages of a local app until the answer to `id`.
fn wait_for(agent: &mut Agent, id: u64, limit: Duration, stop: &Stop) -> Result<Value, Error> {
    let end = Instant::now() + limit;
    loop {
        let left = end.checked_duration_since(Instant::now()).ok_or("The app took too long")?;
        if stop.is_stopped() {
            return Err(STOPPED.into());
        }
        let message = match agent.poll(left.min(TICK)) {
            Ok(Some(message)) => message,
            Ok(None) => continue,
            Err(halt) => return Err(Error::Failed(halt.reason())),
        };
        if message.get("method").is_none() {
            if message["id"] == id {
                return Ok(message);
            }
            continue;
        }
        // The app can ask too. Crewdy offers it nothing, but an app can wait for the answer.
        if let Some(theirs) = message.get("id").filter(|id| !id.is_null()) {
            let answer = if message["method"] == "ping" {
                json!({"jsonrpc": "2.0", "id": theirs, "result": {}})
            } else {
                json!({"jsonrpc": "2.0", "id": theirs, "error": {"code": NO_METHOD, "message": "Crewdy does not offer this"}})
            };
            agent.send(&answer).map_err(|_| "The app ended in the middle of the work")?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::tests::{answer, serve};

    const JSON: &str = "Content-Type: application/json\r\n";

    fn reply(id: u64, result: &Value) -> String {
        answer("200 OK", JSON, &json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string())
    }

    #[test]
    fn a_web_app_starts_lists_and_calls() {
        let session = answer("200 OK", &format!("{JSON}Mcp-Session-Id: s1\r\n"), r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26"}}"#);
        let event = "data: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/message\"}\n\ndata: {\"jsonrpc\":\"2.0\",\"id\":4,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"a\"},{\"type\":\"image\"}]}}\n\n";
        let (url, server) = serve(vec![
            session,
            answer("202 Accepted", "", ""),
            reply(2, &json!({"tools": [{"name": "find", "annotations": {"readOnlyHint": true}}], "nextCursor": "p2"})),
            reply(3, &json!({"tools": [{"name": "big", "inputSchema": {"type": "object", "x": "y".repeat(SCHEMA_LIMIT)}}, {"name": "send", "description": "Sends", "inputSchema": {"type": "object", "properties": {}}}, {}]})),
            answer("200 OK", "Content-Type: text/event-stream\r\n", event),
            answer("404 Not Found", "", ""),
        ]);
        let mut client = Client::web(&url, vec![("Authorization".into(), "Bearer t".into())]).unwrap();
        let tools = client.tools().unwrap();
        assert_eq!(tools.iter().map(|tool| (tool.name.as_str(), tool.reads)).collect::<Vec<_>>(), [("find", true), ("big", false), ("send", false)]);
        assert_eq!(tools[1].schema, json!({"type": "object"}));
        let run = Stop::default();
        assert_eq!(client.call("find", &Value::Null, &run).unwrap(), ("a\n[image that Crewdy left out]".into(), true));
        assert!(matches!(client.call("find", &Value::Null, &run), Err(Error::Gone)));
        let got = server.join().unwrap();
        assert!(!got[0].contains("Mcp-Session-Id"));
        assert!(got[4].contains("Mcp-Session-Id: s1\r\n") && got[4].contains("MCP-Protocol-Version: 2025-03-26\r\n"));
        assert!(got[4].contains("Authorization: Bearer t\r\n") && got[4].ends_with(r#""params":{"arguments":{},"name":"find"}}"#), "{}", got[4]);
    }

    #[test]
    fn a_web_app_can_need_a_sign_in() {
        let (url, server) = serve(vec![answer("401 Unauthorized", "WWW-Authenticate: Bearer scope=\"a\"\r\n", "")]);
        assert!(matches!(Client::web(&url, Vec::new()), Err(Error::SignIn(header)) if header == "Bearer scope=\"a\""));
        server.join().unwrap();
    }

    #[test]
    fn a_local_app_answers_and_can_ask_back() {
        // Each `read` takes one line from Crewdy: the start, the notice, the call, and the answer to the app's ping.
        let script = r#"
            read line; echo 'Starting up'; echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18"}}'
            read line; read line
            echo '{"jsonrpc":"2.0","id":"x","method":"ping"}'
            read pong
            case "$pong" in *'"result":{}'*) ;; *) exit 1;; esac
            echo '{"jsonrpc":"2.0","id":2,"result":{"content":[],"structuredContent":{"a":1},"isError":true}}'
        "#;
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        let mut client = Client::local(command, Path::new("/")).unwrap();
        let run = Stop::default();
        assert_eq!(client.call("x", &json!({"b": 2}), &run).unwrap(), ("{\"a\":1}".into(), false));
        assert!(matches!(client.call("x", &Value::Null, &run), Err(Error::Gone | Error::Failed(_))));
    }

    /// Stops a call that would take minutes, and returns its error.
    fn stopped(client: &mut Client) -> String {
        let (stop, start) = (Stop::default(), Instant::now());
        let result = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                stop.stop();
            });
            client.call("x", &Value::Null, &stop)
        });
        assert!(start.elapsed() < Duration::from_secs(10));
        match result {
            Err(Error::Failed(why)) => why,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_stop_ends_a_call_that_runs() {
        let hello = r#"{"jsonrpc":"2.0","id":1,"result":{}}"#;
        let mut command = Command::new("/bin/sh");
        command.args(["-c", &format!("read line; echo '{hello}'; sleep 60")]);
        assert_eq!(stopped(&mut Client::local(command, Path::new("/")).unwrap()), STOPPED);
        // The server says that more comes, so the call waits.
        let events = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 999\r\n\r\n: wait\n\n";
        let ok = |body: &str| answer("200 OK", JSON, body);
        let (url, server) = serve(vec![ok(hello), ok(""), events.into(), ok("")]);
        assert_eq!(stopped(&mut Client::web(&url, Vec::new()).unwrap()), STOPPED);
        assert!(server.join().unwrap()[3].contains(r#""method":"notifications/cancelled","params":{"reason""#));
    }

    #[test]
    fn a_long_result_is_cut() {
        let (text, ok) = read_result(&json!({"content": [{"type": "text", "text": "é".repeat(RESULT_LIMIT + 1)}]}));
        assert!(ok && text.ends_with("é\n[Crewdy cut the rest]"));
    }
}
