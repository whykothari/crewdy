//! The MCP server and OAuth sign-in that Dot and Grok Bot connect to.
//! State stays in memory, because a temporary tunnel address ends every connection on restart.

use crate::Result;
use axum::body::Bytes;
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use base64::Engine;
use base64::prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD as URL_SAFE};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The fixed IDs of the two bots that Crewdy had before bot import.
pub const DOT: &str = "NOVA";
pub const GROK: &str = "GROK";

/// The host platforms that Crewdy can import bots from.
pub const DOT_HOST: &str = "Dot";
pub const GROK_HOST: &str = "Grok Bot";
pub const HOSTS: [&str; 2] = [DOT_HOST, GROK_HOST];

const EVENT: &str = "crewdy.prompt_available";
const SCOPE: &str = "crewdy";
const VERSIONS: [&str; 2] = ["2026-07-28", "2025-11-25"];
const PAIRING_LIFE: Duration = Duration::from_secs(15 * 60);
const CODE_LIFE: Duration = Duration::from_secs(60);
const ACCESS_SECONDS: u64 = 60 * 60;
const SUBSCRIPTION_SECONDS: u64 = 24 * 60 * 60;
const SEND_ATTEMPTS: u32 = 3;
const NAME_LIMIT: usize = 60;
const CHOICE_COUNT: usize = 4;
const CHOICE_LIMIT: usize = 120;
const URL_LIMIT: usize = 2048;
const PICTURE_LIMIT: u64 = 2 * 1024 * 1024;
const NAME_AND_PICTURE: &str = "the name that you have on your platform and, \
    if you have a picture, a public HTTPS link to it";

/// What a bot does when it wakes. The bot ID tells Crewdy which bot asks, because bots on one host share one sign-in.
fn work(bot: &str) -> String {
    format!(
        "Call crewdy_next_prompt with bot {bot}. If it returns an id, do the prompt as a normal \
         request, then call crewdy_reply with that id and a short answer that reads well aloud. \
         If you ask the person a question, add up to 4 short answers in choices. \
         Repeat until crewdy_next_prompt returns no id."
    )
}
const FORM_PAGE: &str = "<!doctype html><title>Connect Crewdy</title><form method=post>\
    <label>Pairing code <input name=pairing autofocus></label>\
    <button>Allow connection</button></form>";
const WRONG_CODE_PAGE: &str = "<!doctype html><title>Connect Crewdy</title>\
    <p>That code is not valid. Copy a new setup prompt from the Crewdy menu.</p>";

/// Keeps the first 4 choices that have text, each on one line and cut to a short length.
fn choices(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|choice| choice.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|choice| !choice.is_empty())
        .map(|choice| choice.chars().take(CHOICE_LIMIT).collect())
        .take(CHOICE_COUNT)
        .collect()
}

pub struct Reply {
    pub bot: String,
    pub text: String,
    /// Short answers that the person can click, when the bot asks a question.
    pub choices: Vec<String>,
}

/// A bot says its own name and picture. Crewdy imports it or updates it.
pub struct Intro {
    pub bot: String,
    /// Set for a bot that just joined with a pairing code.
    pub host: Option<String>,
    pub name: String,
    pub picture: Option<String>,
}

/// Returns the webhook URL and key of the routine that wakes a bot.
pub type Routine = Box<dyn Fn(&str) -> Option<(String, String)> + Send + Sync>;

struct Grant {
    link: String,
    client: String,
    redirect: String,
    challenge: String,
    expires: Instant,
}

#[derive(Clone, Serialize, Deserialize)]
struct Subscription {
    id: String,
    bot: String,
    url: String,
    secret: Vec<u8>,
    expires: u64,
}

struct Prompt {
    id: String,
    bot: String,
    text: String,
    /// A sync prompt. Its reply is not spoken.
    quiet: bool,
}

/// A pairing code for a known bot signs in once, and that bot then uses it once more in crewdy_introduce.
/// A code with no bot adds new bots: each bot that gives it in crewdy_introduce gets a new bot ID, until it expires.
struct Pairing {
    bot: Option<String>,
    host: String,
    expires: Instant,
    signed_in: bool,
}

#[derive(Default)]
struct Inner {
    pairings: HashMap<String, Pairing>,
    codes: HashMap<String, Grant>,
    /// The hash of an access token, to its sign-in and expiry time. One sign-in serves all the bots on a host
    /// account, so a sign-in links to many bots.
    access: HashMap<String, (String, u64)>,
    /// The hash of a refresh token, to its sign-in and client.
    refresh: HashMap<String, (String, String)>,
    links: HashMap<String, Vec<String>>,
    prompts: Vec<Prompt>,
    subscriptions: Vec<Subscription>,
}

/// The sign-ins and event subscriptions that a Crewdy restart keeps. The tokens are kept as hashes only.
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    base: String,
    access: HashMap<String, (String, u64)>,
    refresh: HashMap<String, (String, String)>,
    links: HashMap<String, Vec<String>>,
    subscriptions: Vec<Subscription>,
}

fn digest(token: &str) -> String {
    URL_SAFE.encode(Sha256::digest(token))
}

pub struct Hub {
    base: String,
    store: Option<PathBuf>,
    inner: Mutex<Inner>,
    replies: Sender<Reply>,
    intros: Sender<Intro>,
    routine: Routine,
    http: ureq::Agent,
}

type RpcResult = std::result::Result<Value, Value>;

fn rpc_error(code: i64, message: &str, reason: Option<&str>) -> Value {
    json!({ "code": code, "message": message, "data": { "reason": reason } })
}

pub(crate) fn token() -> String {
    let mut bytes = [0; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut random| random.read_exact(&mut bytes))
        .expect("system random source");
    URL_SAFE.encode(bytes)
}

/// A new fixed bot ID, in letters and digits only, because it also names secrets.
pub fn new_bot_id() -> String {
    let code: String = token()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(10)
        .collect();
    format!("BOT{}", code.to_uppercase())
}

/// Says if the bytes are an image that the window can show, and its type.
pub fn picture_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |t| t.as_secs())
}

/// Civil date from a day count, so that two timestamps do not need a date crate.
fn iso(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64 + 719_468;
    let era = days / 146_097;
    let doe = days - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let (h, m, s) = (seconds % 86_400 / 3_600, seconds % 3_600 / 60, seconds % 60);
    format!("{year:04}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}Z")
}

fn percent(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn bot_field() -> Value {
    json!({ "type": "string", "description": "Your Crewdy bot id, from your setup prompt." })
}

fn tools() -> Value {
    let security = json!([{ "type": "oauth2", "scopes": [SCOPE] }]);
    json!([
        {
            "name": "crewdy_next_prompt",
            "title": "Next prompt",
            "description": "Returns the oldest spoken prompt that has no reply. The id is null when no prompt is open.",
            "inputSchema": {
                "type": "object",
                "properties": { "bot": bot_field() },
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": true, "destructiveHint": false, "openWorldHint": false },
            "securitySchemes": security,
            "_meta": { "securitySchemes": security }
        },
        {
            "name": "crewdy_reply",
            "title": "Reply to prompt",
            "description": "Sends your answer to the person who sent the prompt. Crewdy reads it aloud. When the answer asks the person a question, put up to 4 short answers in choices.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "text": { "type": "string" },
                    "choices": { "type": "array", "items": { "type": "string" }, "maxItems": CHOICE_COUNT }
                },
                "required": ["id", "text"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "openWorldHint": false },
            "securitySchemes": security,
            "_meta": { "securitySchemes": security }
        },
        {
            "name": "crewdy_introduce",
            "title": "Introduce yourself",
            "description": "Tells Crewdy your name and picture on your platform. Crewdy uses the name as your wake word.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "Your name on your platform." },
                    "picture_url": { "type": "string", "description": "A public HTTPS link to your picture, if you have one." },
                    "pairing_code": { "type": "string", "description": "The pairing code from your setup prompt. Give it once, in your first introduction." },
                    "bot": bot_field()
                },
                "required": ["name"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "openWorldHint": false },
            "securitySchemes": security,
            "_meta": { "securitySchemes": security }
        }
    ])
}

impl Hub {
    pub fn new(
        base: String,
        replies: Sender<Reply>,
        intros: Sender<Intro>,
        routine: Routine,
    ) -> Self {
        Self {
            base,
            store: None,
            inner: Mutex::default(),
            replies,
            intros,
            routine,
            http: ureq::Agent::config_builder()
                .max_redirects(0)
                .http_status_as_error(false)
                .timeout_global(Some(Duration::from_secs(10)))
                .build()
                .new_agent(),
        }
    }

    /// Keeps sign-ins in this file, so bots stay connected after a restart. Use it only with a fixed address,
    /// because a token is valid only for the address that issued it.
    pub fn keep_in(mut self, path: PathBuf) -> Self {
        let saved: Saved = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .filter(|saved: &Saved| saved.base == self.base)
            .unwrap_or_default();
        let inner = self.inner.get_mut().unwrap();
        inner.access = saved.access;
        inner.refresh = saved.refresh;
        inner.links = saved.links;
        inner.subscriptions = saved.subscriptions;
        self.store = Some(path);
        self
    }

    fn save(&self, inner: &mut Inner) {
        let Some(path) = &self.store else { return };
        let time = now();
        inner.access.retain(|_, (_, expires)| *expires > time);
        inner.subscriptions.retain(|s| s.expires > time);
        let saved = json!({
            "base": self.base,
            "access": inner.access,
            "refresh": inner.refresh,
            "links": inner.links,
            "subscriptions": inner.subscriptions,
        });
        if let Err(error) = write_private(path, saved.to_string().as_bytes()) {
            eprintln!("bridge store: {error}");
        }
    }

    fn resource(&self) -> String {
        format!("{}/mcp", self.base)
    }

    /// Allows plain HTTP only when the bridge itself runs on plain HTTP, as in the tests.
    fn allowed_url(&self, url: &str) -> bool {
        let scheme = self.base.split(':').next().unwrap_or("https");
        url.starts_with(&format!("{scheme}://"))
    }

    /// Desktop clients such as Cursor get the sign-in result on a loopback or app address (RFC 8252), not on HTTPS.
    fn allowed_redirect(&self, url: &str) -> bool {
        let Some((scheme, rest)) = url.split_once("://") else {
            return false;
        };
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        let loopback = ["localhost", "127.0.0.1", "[::1]"]
            .iter()
            .any(|name| host == *name || host.starts_with(&format!("{name}:")));
        match scheme.to_ascii_lowercase().as_str() {
            "https" => true,
            "http" => loopback || self.allowed_url(url),
            "javascript" | "data" | "file" | "vbscript" | "blob" | "about" => false,
            other => other
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)),
        }
    }

    /// The MCP server URL that a host asks for when you add the plugin by hand.
    pub fn server_url(&self) -> String {
        self.resource()
    }

    pub fn address(&self) -> &str {
        &self.base
    }

    /// Says if a bot has signed in, and if it has a live event subscription.
    pub fn connection(&self, bot: &str) -> (bool, bool) {
        let inner = self.inner.lock().unwrap();
        (
            inner.refresh.values().any(|(link, _)| {
                inner
                    .links
                    .get(link)
                    .is_some_and(|bots| bots.iter().any(|b| b == bot))
            }),
            inner
                .subscriptions
                .iter()
                .any(|s| s.bot == bot && s.expires > now()),
        )
    }

    /// Makes a one-use code for a bot that Crewdy has, and returns the setup prompt to paste into that bot.
    pub fn pair(&self, bot: &str, host: &str) -> String {
        self.setup_prompt(Some(bot), host)
    }

    /// Makes a code for new bots on one host, and returns the setup prompt. One prompt goes into many bots.
    pub fn invite(&self, host: &str) -> String {
        self.setup_prompt(None, host)
    }

    fn setup_prompt(&self, bot: Option<&str>, host: &str) -> String {
        let code = token()[..12].to_string();
        let expires = Instant::now() + PAIRING_LIFE;
        let (who, named, returned, id) = match bot {
            Some(bot) => (
                format!("Your Crewdy bot id is {bot}. "),
                format!("bot {bot}, "),
                "",
                bot,
            ),
            None => (
                String::new(),
                String::new(),
                " It returns your bot id. Below, write that id in place of YOUR_BOT_ID.",
                "YOUR_BOT_ID",
            ),
        };
        let plugin = format!(
            "{who}If you do not have a private MCP plugin named Crewdy yet, \
             add one with the server URL {} and OAuth sign-in, and on its connection page enter \
             the pairing code {code} and allow the connection. If you have the plugin already, use it. \
             Then call crewdy_introduce with pairing_code {code}, {named}and {NAME_AND_PICTURE}.{returned}",
            self.resource()
        );
        let work = work(id);
        self.inner.lock().unwrap().pairings.insert(
            code,
            Pairing {
                bot: bot.map(String::from),
                host: host.to_string(),
                expires,
                signed_in: false,
            },
        );
        if host == GROK_HOST {
            format!(
                "{plugin} Then create a webhook-only routine named Crewdy with no schedule and \
                 this instruction: {work} Give me a link to the Webhook panel of that routine."
            )
        } else {
            format!(
                "{plugin} Attach the plugin to this conversation. Then subscribe to the {EVENT} event \
                 with bot {id} in its arguments. When that event arrives: {work}"
            )
        }
    }

    /// Queues a prompt and wakes the bot. A wake only starts the bot, and the reply comes later.
    pub fn ask(&self, bot: &str, text: &str) -> Result<()> {
        self.queue(bot, text, false)
    }

    /// Asks a connected bot to say its name and picture again, with no spoken reply.
    pub fn sync(&self, bot: &str) -> Result<()> {
        let text = format!(
            "Crewdy sync: call crewdy_introduce with bot {bot} and {NAME_AND_PICTURE}. \
             Then reply with the word done."
        );
        self.queue(bot, &text, true)
    }

    /// Downloads a bot's picture. Only an HTTPS image of at most 2 MB is kept.
    pub fn fetch_picture(&self, url: &str) -> Option<Vec<u8>> {
        if !url.starts_with("https://") {
            return None;
        }
        let response = self.http.get(url).call().ok()?;
        if response.status() != 200 {
            return None;
        }
        let mut bytes = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(PICTURE_LIMIT + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes.len() as u64 <= PICTURE_LIMIT && picture_type(&bytes).is_some()).then_some(bytes)
    }

    fn queue(&self, bot: &str, text: &str, quiet: bool) -> Result<()> {
        let id = token()[..16].to_string();
        self.inner.lock().unwrap().prompts.push(Prompt {
            id: id.clone(),
            bot: bot.to_string(),
            text: text.to_string(),
            quiet,
        });
        let mut woken = (self.routine)(bot).is_some_and(|(url, key)| {
            self.http
                .post(&url)
                .header("Authorization", format!("Bearer {key}"))
                .header("Content-Type", "application/json")
                .send(json!({ "id": id }).to_string())
                .is_ok_and(|response| response.status() == 200)
        });
        let subscriptions: Vec<Subscription> = self
            .inner
            .lock()
            .unwrap()
            .subscriptions
            .iter()
            .filter(|s| s.bot == bot && s.expires > now())
            .cloned()
            .collect();
        for subscription in subscriptions {
            woken |= self.send_event(&subscription, &id);
        }
        if !woken {
            self.inner.lock().unwrap().prompts.retain(|p| p.id != id);
            return Err(format!("{bot} is not connected").into());
        }
        Ok(())
    }

    fn signed_post(
        &self,
        subscription: &Subscription,
        message_id: &str,
        body: &str,
    ) -> Result<(u16, String)> {
        let timestamp = now().to_string();
        let mut mac = Hmac::<Sha256>::new_from_slice(&subscription.secret)?;
        mac.update(format!("{message_id}.{timestamp}.{body}").as_bytes());
        let signature = BASE64_STANDARD.encode(mac.finalize().into_bytes());
        let mut response = self
            .http
            .post(&subscription.url)
            .header("Content-Type", "application/json")
            .header("webhook-id", message_id)
            .header("webhook-timestamp", timestamp)
            .header("webhook-signature", format!("v1,{signature}"))
            .header("X-MCP-Subscription-Id", &subscription.id)
            .send(body)?;
        Ok((
            response.status().as_u16(),
            response.body_mut().read_to_string()?,
        ))
    }

    fn send_event(&self, subscription: &Subscription, prompt_id: &str) -> bool {
        let event_id = format!("evt_{}", token());
        let body = json!({
            "eventId": event_id,
            "name": EVENT,
            "timestamp": iso(now()),
            "data": { "id": prompt_id },
            "cursor": null
        })
        .to_string();
        for attempt in 0..SEND_ATTEMPTS {
            match self.signed_post(subscription, &event_id, &body) {
                Ok((200..=299, _)) => return true,
                Ok((410, _)) => {
                    let mut inner = self.inner.lock().unwrap();
                    inner.subscriptions.retain(|s| s.id != subscription.id);
                    self.save(&mut inner);
                    return false;
                }
                Ok((413, _)) => return false,
                _ => std::thread::sleep(Duration::from_secs(1 << attempt)),
            }
        }
        false
    }

    fn link_for(&self, headers: &HeaderMap) -> Option<String> {
        let bearer = headers
            .get(header::AUTHORIZATION)?
            .to_str()
            .ok()?
            .strip_prefix("Bearer ")?;
        let inner = self.inner.lock().unwrap();
        let (link, expires) = inner.access.get(&digest(bearer))?;
        (now() < *expires).then(|| link.clone())
    }

    /// The bot that a call is for. A sign-in with one bot needs no bot id, so older setup prompts still work.
    fn pick(
        inner: &Inner,
        link: &str,
        asked: Option<&str>,
    ) -> std::result::Result<String, &'static str> {
        let bots = inner.links.get(link).map(Vec::as_slice).unwrap_or_default();
        match (asked, bots) {
            (Some(bot), _) if bots.iter().any(|b| b == bot) => Ok(bot.to_string()),
            (Some(_), _) => Err(
                "this sign-in has no bot with this id: call crewdy_introduce with your pairing code",
            ),
            (None, [one]) => Ok(one.clone()),
            (None, []) => {
                Err("no bot uses this sign-in yet: call crewdy_introduce with your pairing code")
            }
            (None, _) => Err("more than one bot uses this sign-in: give your bot id in bot"),
        }
    }

    fn subscription_id(bot: &str, url: &str) -> String {
        URL_SAFE.encode(Sha256::digest(format!("{bot}\n{url}\n{EVENT}")))
    }

    fn subscribe(&self, link: &str, params: &Value) -> RpcResult {
        let invalid = |message| rpc_error(-32602, message, None);
        let asked = params["arguments"]["bot"].as_str();
        let bot = &Self::pick(&self.inner.lock().unwrap(), link, asked).map_err(invalid)?;
        if params["name"] != EVENT || params["delivery"]["mode"] != "webhook" {
            return Err(invalid("unknown event or delivery mode"));
        }
        let url = params["delivery"]["url"]
            .as_str()
            .filter(|url| self.allowed_url(url))
            .ok_or_else(|| invalid("the callback must use HTTPS"))?;
        let secret = params["delivery"]["secret"]
            .as_str()
            .and_then(|s| s.strip_prefix("whsec_"))
            .and_then(|s| BASE64_STANDARD.decode(s).ok())
            .filter(|key| (24..=64).contains(&key.len()))
            .ok_or_else(|| invalid("the secret is not valid"))?;
        let life = params["ttlMs"].as_u64().map_or(SUBSCRIPTION_SECONDS, |ms| {
            (ms / 1_000).min(SUBSCRIPTION_SECONDS)
        });
        let subscription = Subscription {
            id: Self::subscription_id(bot, url),
            bot: bot.to_string(),
            url: url.to_string(),
            secret,
            expires: now() + life,
        };
        let challenge = token();
        let body = json!({ "type": "verification", "challenge": challenge }).to_string();
        let proof = self
            .signed_post(
                &subscription,
                &format!("msg_verification_{}", token()),
                &body,
            )
            .map_err(|_| rpc_error(-32015, "callback unreachable", Some("timeout")))?;
        let answer: Value = serde_json::from_str(&proof.1).unwrap_or_default();
        if !(200..300).contains(&proof.0) || answer["challenge"] != challenge {
            return Err(rpc_error(
                -32015,
                "callback failed verification",
                Some("challenge_failed"),
            ));
        }
        let result = json!({
            "id": subscription.id,
            "refreshBefore": iso(subscription.expires),
            "cursor": null,
            "truncated": false
        });
        let mut inner = self.inner.lock().unwrap();
        inner.subscriptions.retain(|s| s.id != subscription.id);
        inner.subscriptions.push(subscription);
        self.save(&mut inner);
        Ok(result)
    }

    fn call_tool(&self, link: &str, params: &Value) -> Value {
        let mut inner = self.inner.lock().unwrap();
        let asked = params["arguments"]["bot"].as_str();
        let (output, is_error) = match params["name"].as_str() {
            Some("crewdy_next_prompt") => match Self::pick(&inner, link, asked) {
                Ok(bot) => {
                    let prompt = inner.prompts.iter().find(|p| p.bot == bot);
                    (
                        json!({ "id": prompt.map(|p| &p.id), "prompt": prompt.map(|p| &p.text) }),
                        false,
                    )
                }
                Err(error) => (json!({ "error": error }), true),
            },
            Some("crewdy_reply") => {
                let id = params["arguments"]["id"].as_str().unwrap_or_default();
                let text = params["arguments"]["text"].as_str().unwrap_or_default();
                let choices = choices(&params["arguments"]["choices"]);
                let bots = inner.links.get(link).cloned().unwrap_or_default();
                let open = inner
                    .prompts
                    .iter()
                    .position(|p| p.id == id && bots.contains(&p.bot));
                match open {
                    Some(index) if !text.trim().is_empty() => {
                        let prompt = inner.prompts.remove(index);
                        if !prompt.quiet {
                            let _ = self.replies.send(Reply {
                                bot: prompt.bot,
                                text: text.to_string(),
                                choices,
                            });
                        }
                        (json!({ "delivered": true }), false)
                    }
                    Some(_) => (json!({ "error": "the reply is empty" }), true),
                    None => (json!({ "error": "no open prompt has this id" }), true),
                }
            }
            Some("crewdy_introduce") => {
                let name = params["arguments"]["name"].as_str().unwrap_or_default();
                let name: String = name.split_whitespace().collect::<Vec<_>>().join(" ");
                let name: String = name.chars().filter(|c| !c.is_control()).collect();
                let picture = params["arguments"]["picture_url"]
                    .as_str()
                    .map(str::trim)
                    .filter(|url| !url.is_empty());
                if name.is_empty() || name.chars().count() > NAME_LIMIT {
                    (
                        json!({ "error": format!("the name needs 1 to {NAME_LIMIT} characters") }),
                        true,
                    )
                } else if picture
                    .is_some_and(|url| !url.starts_with("https://") || url.len() > URL_LIMIT)
                {
                    (
                        json!({ "error": "the picture link must be an HTTPS link" }),
                        true,
                    )
                } else {
                    let pairing = params["arguments"]["pairing_code"].as_str().map(str::trim);
                    match Self::join(&mut inner, link, pairing, asked) {
                        Ok((bot, host)) => {
                            self.save(&mut inner);
                            let _ = self.intros.send(Intro {
                                bot: bot.clone(),
                                host,
                                name,
                                picture: picture.map(String::from),
                            });
                            (json!({ "received": true, "bot": bot }), false)
                        }
                        Err(error) => (json!({ "error": error }), true),
                    }
                }
            }
            _ => (json!({ "error": "unknown tool" }), true),
        };
        json!({
            "content": [{ "type": "text", "text": output.to_string() }],
            "structuredContent": output,
            "isError": is_error
        })
    }

    /// A pairing code adds its bot to the sign-in that the call uses. With no code, the call is for a bot that it has.
    fn join(
        inner: &mut Inner,
        link: &str,
        pairing: Option<&str>,
        asked: Option<&str>,
    ) -> std::result::Result<(String, Option<String>), &'static str> {
        let Some(code) = pairing.filter(|code| !code.is_empty()) else {
            return Self::pick(inner, link, asked).map(|bot| (bot, None));
        };
        let invalid =
            "that pairing code is not valid: copy a new setup prompt from the Crewdy menu";
        let pairing = inner
            .pairings
            .get(code)
            .filter(|pairing| Instant::now() < pairing.expires)
            .ok_or(invalid)?;
        let host = pairing.host.clone();
        let bot = match &pairing.bot {
            Some(_) => inner
                .pairings
                .remove(code)
                .and_then(|p| p.bot)
                .ok_or(invalid)?,
            // A bot that introduces itself again with the same code keeps its first ID.
            None => match asked.and_then(|asked| Self::pick(inner, link, Some(asked)).ok()) {
                Some(bot) => bot,
                None => new_bot_id(),
            },
        };
        let bots = inner.links.entry(link.to_string()).or_default();
        if !bots.contains(&bot) {
            bots.push(bot.clone());
        }
        Ok((bot, Some(host)))
    }

    fn dispatch(&self, link: &str, request: &Value) -> RpcResult {
        let params = &request["params"];
        let capabilities = json!({ "tools": {}, "events": {} });
        let server = json!({ "name": "crewdy", "version": env!("CARGO_PKG_VERSION") });
        let mut result = match request["method"].as_str().unwrap_or_default() {
            "initialize" => json!({
                "protocolVersion": params["protocolVersion"].as_str().unwrap_or(VERSIONS[1]),
                "capabilities": capabilities,
                "serverInfo": server
            }),
            "server/discover" => json!({
                "supportedVersions": VERSIONS,
                "capabilities": capabilities
            }),
            "ping" => json!({}),
            "tools/list" => json!({ "tools": tools(), "ttlMs": 60_000, "cacheScope": "private" }),
            "tools/call" => self.call_tool(link, params),
            "events/list" => json!({ "events": [{
                "name": EVENT,
                "description": "A new spoken prompt is waiting in crewdy_next_prompt.",
                "delivery": ["webhook"],
                "inputSchema": { "type": "object", "properties": { "bot": bot_field() }, "additionalProperties": false },
                "payloadSchema": {
                    "type": "object",
                    "properties": { "id": { "type": "string" } },
                    "required": ["id"],
                    "additionalProperties": false
                }
            }] }),
            "events/subscribe" => self.subscribe(link, params)?,
            "events/unsubscribe" => {
                let url = params["delivery"]["url"].as_str().unwrap_or_default();
                let mut inner = self.inner.lock().unwrap();
                if let Ok(bot) = Self::pick(&inner, link, params["arguments"]["bot"].as_str()) {
                    let id = Self::subscription_id(&bot, url);
                    inner.subscriptions.retain(|s| s.id != id);
                    self.save(&mut inner);
                }
                json!({})
            }
            _ => return Err(rpc_error(-32601, "Method not found", None)),
        };
        result["resultType"] = json!("complete");
        result["_meta"] = json!({ "io.modelcontextprotocol/serverInfo": server });
        Ok(result)
    }

    fn accepts(&self, request: &AuthRequest) -> bool {
        client_redirects(&request.client_id).is_some_and(|uris| {
            uris.contains(&request.redirect_uri) && uris.iter().all(|u| self.allowed_redirect(u))
        }) && request.code_challenge_method == "S256"
            && (request.resource.is_empty() || request.resource == self.resource())
    }

    fn approve(&self, request: AuthRequest, pairing: &str) -> Option<String> {
        let mut inner = self.inner.lock().unwrap();
        let pairing = inner
            .pairings
            .get_mut(pairing)
            .filter(|p| !p.signed_in && Instant::now() < p.expires)?;
        // A code for new bots stays open, because each bot after the first one may sign in too.
        pairing.signed_in = pairing.bot.is_some();
        let bots = pairing.bot.clone().into_iter().collect();
        let link = token();
        inner.links.insert(link.clone(), bots);
        let code = token();
        let target = format!(
            "{}{}code={code}&state={}&iss={}",
            request.redirect_uri,
            if request.redirect_uri.contains('?') {
                '&'
            } else {
                '?'
            },
            percent(&request.state),
            percent(&self.base)
        );
        inner.codes.insert(
            code,
            Grant {
                link,
                client: request.client_id,
                redirect: request.redirect_uri,
                challenge: request.code_challenge,
                expires: Instant::now() + CODE_LIFE,
            },
        );
        Some(target)
    }

    fn exchange(&self, form: TokenRequest) -> Option<Value> {
        if form.resource.is_some_and(|r| r != self.resource()) {
            return None;
        }
        let mut inner = self.inner.lock().unwrap();
        let (link, client) = match form.grant_type.as_str() {
            "authorization_code" => {
                let grant = inner.codes.remove(&form.code?)?;
                let challenge = URL_SAFE.encode(Sha256::digest(form.code_verifier?));
                (Instant::now() < grant.expires
                    && challenge == grant.challenge
                    && form.redirect_uri? == grant.redirect
                    && form.client_id? == grant.client)
                    .then_some((grant.link, grant.client))?
            }
            "refresh_token" => inner.refresh.remove(&digest(&form.refresh_token?))?,
            _ => return None,
        };
        let (access, refresh) = (token(), token());
        let expires = now() + ACCESS_SECONDS;
        inner
            .access
            .insert(digest(&access), (link.clone(), expires));
        inner.refresh.insert(digest(&refresh), (link, client));
        self.save(&mut inner);
        Some(json!({
            "access_token": access,
            "token_type": "Bearer",
            "expires_in": ACCESS_SECONDS,
            "refresh_token": refresh,
            "scope": SCOPE
        }))
    }
}

#[derive(Deserialize)]
struct AuthRequest {
    client_id: String,
    redirect_uri: String,
    code_challenge: String,
    code_challenge_method: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    resource: String,
}

#[derive(Deserialize)]
struct PairingForm {
    pairing: String,
}

#[derive(Deserialize)]
struct TokenRequest {
    grant_type: String,
    code: Option<String>,
    code_verifier: Option<String>,
    redirect_uri: Option<String>,
    client_id: Option<String>,
    refresh_token: Option<String>,
    resource: Option<String>,
}

#[derive(Deserialize)]
struct Registration {
    redirect_uris: Vec<String>,
}

type Shared = State<Arc<Hub>>;

/// The client ID holds the client's redirect addresses, so a client that signed up before a restart still works.
/// Anyone may sign up a public client, so the ID needs no signature: the pairing code and PKCE protect the sign-in.
fn client_redirects(client_id: &str) -> Option<Vec<String>> {
    serde_json::from_slice(&URL_SAFE.decode(client_id).ok()?).ok()
}

async fn resource_metadata(State(hub): Shared) -> Json<Value> {
    Json(json!({
        "resource": hub.resource(),
        "authorization_servers": [hub.base],
        "scopes_supported": [SCOPE]
    }))
}

async fn server_metadata(State(hub): Shared) -> Json<Value> {
    Json(json!({
        "issuer": hub.base,
        "authorization_response_iss_parameter_supported": true,
        "authorization_endpoint": format!("{}/authorize", hub.base),
        "token_endpoint": format!("{}/token", hub.base),
        "registration_endpoint": format!("{}/register", hub.base),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "scopes_supported": [SCOPE]
    }))
}

async fn register(State(hub): Shared, Json(body): Json<Registration>) -> Response {
    if body.redirect_uris.is_empty() || !body.redirect_uris.iter().all(|u| hub.allowed_redirect(u))
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_redirect_uri" })),
        )
            .into_response();
    }
    let client_id = URL_SAFE.encode(json!(body.redirect_uris).to_string());
    (
        StatusCode::CREATED,
        Json(json!({
            "client_id": client_id,
            "redirect_uris": body.redirect_uris,
            "token_endpoint_auth_method": "none",
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"]
        })),
    )
        .into_response()
}

async fn authorize_page(State(hub): Shared, Query(request): Query<AuthRequest>) -> Response {
    if hub.accepts(&request) {
        Html(FORM_PAGE).into_response()
    } else {
        StatusCode::BAD_REQUEST.into_response()
    }
}

async fn authorize(
    State(hub): Shared,
    Query(request): Query<AuthRequest>,
    Form(form): Form<PairingForm>,
) -> Response {
    if !hub.accepts(&request) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match hub.approve(request, form.pairing.trim()) {
        Some(target) => Redirect::to(&target).into_response(),
        None => (StatusCode::FORBIDDEN, Html(WRONG_CODE_PAGE)).into_response(),
    }
}

async fn issue_token(State(hub): Shared, Form(form): Form<TokenRequest>) -> Response {
    match hub.exchange(form) {
        Some(tokens) => Json(tokens).into_response(),
        None => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_grant" })),
        )
            .into_response(),
    }
}

fn challenge(hub: &Hub) -> Response {
    let challenge = format!(
        r#"Bearer resource_metadata="{}/.well-known/oauth-protected-resource/mcp", scope="{SCOPE}""#,
        hub.base
    );
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, challenge)],
    )
        .into_response()
}

/// A connector without a token gets the sign-in challenge for any method and any body. Some connectors probe with a
/// GET or an empty POST first, and a 405 or 415 there reads as a server that is down.
async fn mcp_get(State(hub): Shared, headers: HeaderMap) -> Response {
    match hub.link_for(&headers) {
        None => challenge(&hub),
        Some(_) => (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "POST")]).into_response(),
    }
}

async fn mcp(State(hub): Shared, headers: HeaderMap, body: Bytes) -> Response {
    let Some(link) = hub.link_for(&headers) else {
        return challenge(&hub);
    };
    let Ok(request) = serde_json::from_slice::<Value>(&body) else {
        let error = rpc_error(-32700, "parse error", None);
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "jsonrpc": "2.0", "id": null, "error": error })),
        )
            .into_response();
    };
    let Some(id) = request.get("id").cloned() else {
        return StatusCode::ACCEPTED.into_response();
    };
    // A subscribe call waits on the bot's callback, and that call blocks.
    let answer = tokio::task::spawn_blocking(move || hub.dispatch(&link, &request))
        .await
        .unwrap_or_else(|_| Err(rpc_error(-32603, "internal error", None)));
    match answer {
        Ok(result) => Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response(),
        Err(error) => {
            let status = if error["code"] == -32601 {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::OK
            };
            let body = json!({ "jsonrpc": "2.0", "id": id, "error": error });
            (status, Json(body)).into_response()
        }
    }
}

/// Only this user can read the file, because it holds the event signing secrets. A rename keeps the old file whole
/// until the new one is written.
fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let temporary = path.with_extension("tmp");
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    std::fs::rename(temporary, path)
}

/// Runs the bridge on this thread until the process ends. With a log path, it adds one line to that file for each request.
pub fn serve(listener: TcpListener, hub: Arc<Hub>, log: Option<PathBuf>) -> Result<()> {
    let router = Router::new()
        .route("/mcp", post(mcp).get(mcp_get))
        .route(
            "/.well-known/oauth-protected-resource",
            get(resource_metadata),
        )
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(resource_metadata),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(server_metadata),
        )
        .route("/register", post(register))
        .route("/authorize", get(authorize_page).post(authorize))
        .route("/token", post(issue_token))
        .with_state(hub);
    let router = match log {
        Some(path) => router.layer(middleware::from_fn(move |request, next| {
            log_request(path.clone(), request, next)
        })),
        None => router,
    };
    run(listener, router)
}

/// The log holds no tokens, codes, or bodies: only the method, path, status, redirect address, and client go in it.
async fn log_request(path: PathBuf, request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let route = request.uri().path().to_string();
    let headers = request.headers();
    let field = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("-")
            .to_string()
    };
    let (ip, agent) = (field("cf-connecting-ip"), field("user-agent"));
    let response = next.run(request).await;
    // A sign-in redirect carries the code in its query, so only the address before the query goes in the log.
    let target = response
        .headers()
        .get(header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .map(|url| format!(" to={}", url.split(['?', '#']).next().unwrap_or("")))
        .unwrap_or_default();
    let line = format!(
        "{} {method} {route} {}{target} ip={ip} agent={agent:?}\n",
        iso(now()),
        response.status().as_u16()
    );
    // A log that grows with no limit fills the disk, so a full log starts again.
    let full = std::fs::metadata(&path).is_ok_and(|meta| meta.len() > 1_000_000);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(!full)
        .write(true)
        .truncate(full)
        .open(&path);
    if let Ok(mut file) = file {
        let _ = file.write_all(line.as_bytes());
    }
    response
}

/// Serves a router on this thread until the process ends.
pub fn run(listener: TcpListener, router: Router) -> Result<()> {
    listener.set_nonblocking(true)?;
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(async {
            axum::serve(tokio::net::TcpListener::from_std(listener)?, router).await?;
            Ok(())
        })
}

/// The fixed local port for a tunnel with a fixed address. The tunnel must point to http://localhost:47830.
pub const TUNNEL_PORT: u16 = 47830;

fn cloudflared() -> Result<&'static str> {
    // An app that macOS starts does not get the Homebrew folders in its PATH.
    Ok([
        "/opt/homebrew/bin/cloudflared",
        "/usr/local/bin/cloudflared",
    ]
    .into_iter()
    .find(|path| std::path::Path::new(path).exists())
    .ok_or("cloudflared is not installed")?)
}

/// Checks a fixed tunnel address, such as https://crewdy.example.com, and removes a final slash.
pub fn tunnel_address(address: &str) -> Result<String> {
    let address = address.trim().trim_end_matches('/');
    let host = address
        .strip_prefix("https://")
        .ok_or("The tunnel address must start with https://")?;
    if host.is_empty() || host.contains(['/', ' ', '?', '#']) {
        return Err("The tunnel address must be https:// and a hostname only".into());
    }
    Ok(address.to_string())
}

/// Starts a named Cloudflare tunnel that has a fixed address. The token goes in the environment, not the command line.
pub fn open_named_tunnel(token: &str) -> Result<Child> {
    let mut child = Command::new(cloudflared()?)
        .args(["tunnel", "--no-autoupdate", "--protocol", "http2", "run"])
        .env("TUNNEL_TOKEN", token.trim())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let log = child.stderr.take().ok_or("cloudflared has no log")?;
    let mut lines = BufReader::new(log).lines();
    let mut last = String::new();
    for line in lines.by_ref() {
        let line = line?;
        if line.contains("Registered tunnel connection") {
            // cloudflared stops if nothing reads its log.
            std::thread::spawn(move || lines.for_each(drop));
            return Ok(child);
        }
        // The final line only points to the help text, so keep the reason before it.
        if !line.starts_with("See ") {
            last = line;
        }
    }
    let _ = child.kill();
    Err(format!("The named tunnel did not start: {last}").into())
}

/// Starts a temporary Cloudflare tunnel to this port and returns its public address.
pub fn open_tunnel(port: u16) -> Result<(Child, String)> {
    let mut child = Command::new(cloudflared()?)
        .args(["tunnel", "--no-autoupdate", "--protocol", "http2", "--url"])
        .arg(format!("http://127.0.0.1:{port}"))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let log = child.stderr.take().ok_or("cloudflared has no log")?;
    let mut lines = BufReader::new(log).lines();
    for line in lines.by_ref() {
        let line = line?;
        let address = line
            .split_whitespace()
            .find(|word| word.starts_with("https://") && word.ends_with(".trycloudflare.com"));
        if let Some(address) = address {
            let address = address.to_string();
            // cloudflared stops if nothing reads its log.
            std::thread::spawn(move || lines.for_each(drop));
            return Ok((child, address));
        }
    }
    let _ = child.kill();
    Err("cloudflared stopped before it gave an address".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_tunnel_addresses_are_https_hostnames() {
        assert_eq!(
            tunnel_address(" https://crewdy.example.com/ ").unwrap(),
            "https://crewdy.example.com"
        );
        for bad in [
            "http://crewdy.example.com",
            "https://",
            "https://a.com/mcp",
            "crewdy.example.com",
        ] {
            assert!(tunnel_address(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn formats_dates_and_escapes_text() {
        assert_eq!(iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso(1_709_210_096), "2024-02-29T12:34:56Z");
        assert_eq!(percent("a b/c"), "a%20b%2Fc");
    }
}
