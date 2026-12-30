//! Starts a browser and talks to it through two pipes that only this program holds. With no port, no command of a bot can
//! reach the browser.

use crate::Result;
use crate::harness::{end, plain_command};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// The browser reads from file 3 and writes to file 4. The shell moves the pipes there and becomes the browser.
const START: &str = r#"exec "$0" "$@" 3<&0 4>&1 </dev/null >/dev/null 2>&1"#;
/// A browser that closes has this long to write its cookies.
const GOODBYE: Duration = Duration::from_secs(3);
const TICK: Duration = Duration::from_millis(50);

type Answer = std::result::Result<Value, String>;

pub struct Pipe {
    /// None after the end, so nothing sends a signal to a group that is gone.
    child: Mutex<Option<Child>>,
    input: Mutex<ChildStdin>,
    /// The calls with no answer yet. None after the browser ended.
    waiting: Mutex<Option<HashMap<u64, Sender<Answer>>>>,
    count: AtomicU64,
}

impl Pipe {
    /// `listen` gets each event: the pipe, the session, the name, and the parameters. It must not wait for an answer.
    pub fn start(program: &Path, args: &[String], listen: impl Fn(&Self, &str, &str, &Value) + Send + 'static) -> Result<Arc<Self>> {
        let mut command = plain_command(Path::new("/bin/sh"));
        command.args(["-c", START]).arg(program).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command.spawn()?;
        let output = child.stdout.take().ok_or("The browser has no output")?;
        let input = child.stdin.take().ok_or("The browser has no input")?;
        let pipe = Arc::new(Self {
            child: Mutex::new(Some(child)),
            input: Mutex::new(input),
            waiting: Mutex::new(Some(HashMap::new())),
            count: AtomicU64::new(1),
        });
        let reader = pipe.clone();
        thread::spawn(move || {
            for message in BufReader::new(output).split(0) {
                let Ok(message) = message else { break };
                let Ok(message) = serde_json::from_slice::<Value>(&message) else { continue };
                match message["id"].as_u64() {
                    Some(id) => reader.answer(id, message),
                    None => listen(&reader, message["sessionId"].as_str().unwrap_or_default(), message["method"].as_str().unwrap_or_default(), &message["params"]),
                }
            }
            // Dropping the senders ends each call that still waits.
            reader.waiting.lock().unwrap().take();
        });
        Ok(pipe)
    }

    fn answer(&self, id: u64, mut message: Value) {
        let waiting = self.waiting.lock().unwrap().as_mut().and_then(|waiting| waiting.remove(&id));
        if let Some(waiting) = waiting {
            let _ = waiting.send(match message["error"]["message"].as_str() {
                Some(error) => Err(error.into()),
                None => Ok(message["result"].take()),
            });
        }
    }

    pub fn is_open(&self) -> bool {
        self.waiting.lock().unwrap().is_some()
    }

    fn write(&self, id: u64, session: &str, method: &str, params: &Value) -> Result<()> {
        let mut message = json!({"id": id, "method": method, "params": params});
        if !session.is_empty() {
            message["sessionId"] = json!(session);
        }
        let mut bytes = message.to_string().into_bytes();
        bytes.push(0);
        self.input.lock().unwrap().write_all(&bytes).map_err(|_| "The browser closed".into())
    }

    /// Sends a command whose answer nobody needs.
    pub fn post(&self, session: &str, method: &str, params: &Value) {
        // A browser that ended needs no command any more.
        let _ = self.write(self.count.fetch_add(1, Ordering::Relaxed), session, method, params);
    }

    pub fn call(&self, session: &str, method: &str, params: &Value, limit: Duration) -> Result<Value> {
        let id = self.count.fetch_add(1, Ordering::Relaxed);
        let (sender, answer) = channel();
        self.waiting.lock().unwrap().as_mut().ok_or("The browser closed")?.insert(id, sender);
        self.write(id, session, method, params)?;
        let answer = answer.recv_timeout(limit);
        if let Some(waiting) = self.waiting.lock().unwrap().as_mut() {
            waiting.remove(&id);
            return Ok(answer.map_err(|_| "The browser did not answer in time")??);
        }
        Ok(answer.map_err(|_| "The browser closed")??)
    }

    /// Lets the browser save its data, then ends all of its processes.
    pub fn close(&self) {
        let mut held = self.child.lock().unwrap();
        let Some(mut child) = held.take() else { return };
        self.post("", "Browser.close", &json!({}));
        let start = Instant::now();
        while start.elapsed() < GOODBYE && self.is_open() {
            thread::sleep(TICK);
        }
        end(&mut child);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_and_events_go_through_the_pipes_and_a_browser_that_ends_answers_nothing() {
        // `cat` gives each message back, so a call looks like an event with an ID, which is an empty answer.
        let echo = Pipe::start(Path::new("/bin/sh"), &["-c".into(), "cat <&3 >&4".into()], |_, _, _, _| {}).unwrap();
        assert_eq!(echo.call("", "A", &json!({}), Duration::from_secs(5)).unwrap(), Value::Null);
        let (sender, events) = channel();
        let script = r#"printf '{"method":"Hi","sessionId":"s","params":{"a":1}}\0' >&4; read -r x <&3"#;
        let pipe = Pipe::start(Path::new("/bin/bash"), &["-c".into(), script.into()], move |_, session, method, params| {
            let _ = sender.send((session.to_string(), method.to_string(), params.clone()));
        })
        .unwrap();
        assert_eq!(events.recv_timeout(Duration::from_secs(5)).unwrap(), ("s".into(), "Hi".into(), json!({"a": 1})));
        pipe.close();
        while pipe.is_open() {
            thread::sleep(TICK);
        }
        assert!(pipe.call("", "A", &json!({}), Duration::from_secs(5)).is_err());
        echo.close();
    }
}
