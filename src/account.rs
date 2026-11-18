//! Crewdy accounts and bot sync with Supabase Auth and the Supabase REST API.
//!
//! The project URL and the publishable key come from the build environment, so a build
//! without them has no accounts and works as before.

use crate::Result;
use crate::bridge::token;
use base64::prelude::{BASE64_URL_SAFE_NO_PAD as URL_SAFE, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const URL: Option<&str> = option_env!("CREWDY_SUPABASE_URL");
const KEY: Option<&str> = option_env!("CREWDY_SUPABASE_ANON_KEY");
/// Add http://127.0.0.1:47823/auth/callback to the Supabase redirect URLs.
pub const CALLBACK_PORT: u16 = 47823;
const CALLBACK_WAIT: Duration = Duration::from_secs(15 * 60);
const SESSION_SERVICE: &str = "crewdy-session";
const SESSION_ACCOUNT: &str = "crewdy";
/// Refresh a little before the token ends, so a request never uses an old token.
const REFRESH_MARGIN: u64 = 60;
pub const PROVIDERS: [&str; 2] = ["apple", "google"];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: u64,
    pub user_id: String,
    pub email: String,
    /// The name and picture that Apple or Google gave. Older saved sessions have none.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
}

/// One bot as the database keeps it. Prompts and replies never leave this computer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BotRow {
    pub bot_id: String,
    pub host: String,
    pub name: String,
    pub alias_name: Option<String>,
    pub voice: Option<String>,
    pub speed: Option<f32>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub is_primary: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Profile {
    pub display_name: Option<String>,
    pub plan: String,
}

pub fn configured() -> bool {
    URL.is_some_and(|u| !u.is_empty()) && KEY.is_some_and(|k| !k.is_empty())
}

fn base() -> Result<(&'static str, &'static str)> {
    match (URL, KEY) {
        (Some(url), Some(key)) if !url.is_empty() && !key.is_empty() => {
            Ok((url.trim_end_matches('/'), key))
        }
        _ => Err("Accounts are not set up in this build of Crewdy".into()),
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .new_agent()
}

/// Sends one request and returns the JSON body, or the message that Supabase gave.
fn request(
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<Value>,
    prefer: Option<&str>,
) -> Result<Value> {
    let (url, key) = base()?;
    let url = format!("{url}{path}");
    let bearer = format!("Bearer {}", token.unwrap_or(key));
    let agent = agent();
    let response = match method {
        "GET" => agent
            .get(&url)
            .header("apikey", key)
            .header("Authorization", &bearer)
            .call(),
        "DELETE" => agent
            .delete(&url)
            .header("apikey", key)
            .header("Authorization", &bearer)
            .call(),
        _ => agent
            .post(&url)
            .header("apikey", key)
            .header("Authorization", &bearer)
            .header("Content-Type", "application/json")
            .header("Prefer", prefer.unwrap_or("return=minimal"))
            .send(body.unwrap_or(Value::Null).to_string()),
    }?;
    let status = response.status().as_u16();
    let text = response.into_body().read_to_string()?;
    let value: Value = if text.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text)?
    };
    if (200..300).contains(&status) {
        Ok(value)
    } else {
        let message = ["msg", "error_description", "message", "error"]
            .iter()
            .find_map(|field| value[field].as_str())
            .unwrap_or("Supabase refused the request");
        Err(message.to_string().into())
    }
}

fn session_from(value: &Value) -> Result<Session> {
    let field = |name: &str| {
        value[name]
            .as_str()
            .map(String::from)
            .ok_or_else(|| format!("Supabase sent no {name}"))
    };
    Ok(Session {
        access_token: field("access_token")?,
        refresh_token: field("refresh_token")?,
        expires_at: value["expires_at"]
            .as_u64()
            .unwrap_or_else(|| now() + value["expires_in"].as_u64().unwrap_or(3600)),
        user_id: value["user"]["id"].as_str().unwrap_or_default().into(),
        email: value["user"]["email"].as_str().unwrap_or_default().into(),
        name: ["full_name", "name"]
            .iter()
            .find_map(|key| meta(value, key)),
        avatar_url: ["avatar_url", "picture"]
            .iter()
            .find_map(|key| meta(value, key)),
    })
}

fn meta(value: &Value, key: &str) -> Option<String> {
    let text = value["user"]["user_metadata"][key].as_str()?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

const AVATAR_LIMIT: u64 = 2 * 1024 * 1024;

/// Downloads the account picture. Only an HTTPS image of at most 2 MB is kept.
pub fn fetch_avatar(url: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    if !url.starts_with("https://") {
        return None;
    }
    let response = agent().get(url).call().ok()?;
    if response.status() != 200 {
        return None;
    }
    let mut bytes = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(AVATAR_LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= AVATAR_LIMIT && crate::bridge::picture_type(&bytes).is_some())
        .then_some(bytes)
}

fn entry() -> Result<keyring::Entry> {
    Ok(keyring::Entry::new(SESSION_SERVICE, SESSION_ACCOUNT)?)
}

fn save(session: &Session) -> Result<()> {
    entry()?.set_password(&serde_json::to_string(session)?)?;
    Ok(())
}

/// The saved session, refreshed when it is near its end. None when nobody is signed in.
pub fn session() -> Option<Session> {
    let saved: Session = serde_json::from_str(&crate::platform::secret(SESSION_SERVICE)?).ok()?;
    if saved.expires_at > now() + REFRESH_MARGIN {
        return Some(saved);
    }
    let body = json!({ "refresh_token": saved.refresh_token });
    let fresh = request(
        "POST",
        "/auth/v1/token?grant_type=refresh_token",
        None,
        Some(body),
        None,
    )
    .and_then(|value| session_from(&value))
    .ok()?;
    save(&fresh).ok()?;
    Some(fresh)
}

/// Creates an account. Supabase sends a confirmation email when the project asks for one.
pub fn sign_up(email: &str, password: &str) -> Result<Option<Session>> {
    let value = request(
        "POST",
        "/auth/v1/signup",
        None,
        Some(json!({ "email": email, "password": password })),
        None,
    )?;
    if value["access_token"].is_string() {
        let session = session_from(&value)?;
        save(&session)?;
        return Ok(Some(session));
    }
    Ok(None)
}

pub fn log_in(email: &str, password: &str) -> Result<Session> {
    let body = json!({ "email": email, "password": password });
    let session = session_from(&request(
        "POST",
        "/auth/v1/token?grant_type=password",
        None,
        Some(body),
        None,
    )?)?;
    save(&session)?;
    Ok(session)
}

pub fn log_out() -> Result<()> {
    if let Some(session) = session() {
        let _ = request(
            "POST",
            "/auth/v1/logout",
            Some(&session.access_token),
            None,
            None,
        );
    }
    match entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn redirect() -> String {
    format!("http://127.0.0.1:{CALLBACK_PORT}/auth/callback")
}

/// A PKCE pair: the secret stays here, and only its hash goes to Supabase.
pub fn pkce() -> (String, String) {
    let verifier = token();
    let challenge = URL_SAFE.encode(Sha256::digest(verifier.as_bytes()));
    (verifier, challenge)
}

fn percent(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The page that signs in with Apple or Google in the browser.
pub fn provider_url(provider: &str, challenge: &str) -> Result<String> {
    if !PROVIDERS.contains(&provider) {
        return Err(format!("Crewdy cannot sign in with {provider}").into());
    }
    let (url, _) = base()?;
    Ok(format!(
        "{url}/auth/v1/authorize?provider={provider}&redirect_to={}&code_challenge={challenge}&code_challenge_method=s256",
        percent(&redirect())
    ))
}

/// Sends an email with a sign-in link that comes back to this computer.
pub fn send_magic_link(email: &str, challenge: &str) -> Result<()> {
    let path = format!("/auth/v1/otp?redirect_to={}", percent(&redirect()));
    let body = json!({ "email": email, "create_user": true, "code_challenge": challenge, "code_challenge_method": "s256" });
    request("POST", &path, None, Some(body), None).map(drop)
}

/// Opens the callback port before the browser or the email link can come back.
pub fn callback_listener() -> Result<TcpListener> {
    TcpListener::bind(("127.0.0.1", CALLBACK_PORT)).map_err(|_| {
        format!("Another app uses port {CALLBACK_PORT}. Close it, then try again.").into()
    })
}

/// Waits for the browser to come back with a code, then trades the code for a session.
pub fn finish(listener: TcpListener, verifier: &str) -> Result<Session> {
    listener.set_nonblocking(true)?;
    let start = Instant::now();
    loop {
        if start.elapsed() > CALLBACK_WAIT {
            return Err("The sign-in link was not used in time".into());
        }
        let (mut stream, _) = match listener.accept() {
            Ok(pair) => pair,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        stream.set_nonblocking(false)?;
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line)?;
        let target = line.split_whitespace().nth(1).unwrap_or_default();
        let query = target.strip_prefix("/auth/callback?").unwrap_or_default();
        let value = |name: &str| {
            query
                .split('&')
                .find_map(|pair| pair.strip_prefix(&format!("{name}=")))
                .map(String::from)
        };
        let (title, result) = match (value("code"), value("error_description")) {
            (Some(code), _) => {
                let body = json!({ "auth_code": code, "code_verifier": verifier });
                match request(
                    "POST",
                    "/auth/v1/token?grant_type=pkce",
                    None,
                    Some(body),
                    None,
                )
                .and_then(|v| session_from(&v))
                {
                    Ok(session) => (
                        "You are signed in to Crewdy. You can close this tab.",
                        Ok(session),
                    ),
                    Err(error) => (
                        "Crewdy could not sign you in. Go back to Crewdy and try again.",
                        Err(error),
                    ),
                }
            }
            (None, Some(error)) => (
                "Crewdy could not sign you in. Go back to Crewdy and try again.",
                Err(error.replace('+', " ").into()),
            ),
            // The browser also asks for a favicon. Ignore it and wait for the real callback.
            (None, None) => {
                let _ = stream.write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
                continue;
            }
        };
        let page = format!(
            "<!doctype html><meta charset=utf-8><title>Crewdy</title><body style=\"font:15px -apple-system,sans-serif;margin:20vh auto;max-width:28em;text-align:center\"><p>{title}</p>"
        );
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
            page.len()
        );
        let session = result?;
        save(&session)?;
        return Ok(session);
    }
}

pub fn profile(session: &Session) -> Result<Profile> {
    let path = format!(
        "/rest/v1/profiles?id=eq.{}&select=display_name,plan",
        session.user_id
    );
    let rows = request("GET", &path, Some(&session.access_token), None, None)?;
    Ok(rows
        .get(0)
        .map(|row| serde_json::from_value(row.clone()))
        .transpose()?
        .unwrap_or_default())
}

pub fn pull_bots(session: &Session) -> Result<Vec<BotRow>> {
    let rows = request(
        "GET",
        "/rest/v1/bots?select=bot_id,host,name,alias_name,voice,speed,pinned,hidden,is_primary",
        Some(&session.access_token),
        None,
        None,
    )?;
    Ok(serde_json::from_value(rows)?)
}

/// Makes the database list match this computer: drop the bots that are gone, then upsert each bot.
/// Gone bots go first and the primary bot goes last, so the database never holds two primary bots.
pub fn push_bots(session: &Session, bots: &[BotRow]) -> Result<()> {
    let keep: Vec<String> = bots
        .iter()
        .map(|bot| format!("\"{}\"", bot.bot_id))
        .collect();
    let path = format!("/rest/v1/bots?bot_id=not.in.({})", percent(&keep.join(",")));
    request("DELETE", &path, Some(&session.access_token), None, None)?;
    let mut ordered: Vec<&BotRow> = bots.iter().collect();
    ordered.sort_by_key(|bot| bot.is_primary);
    let rows: Vec<Value> = ordered
        .into_iter()
        .map(|bot| {
            let mut row = serde_json::to_value(bot).unwrap_or_default();
            row["user_id"] = json!(session.user_id);
            row
        })
        .collect();
    if !rows.is_empty() {
        request(
            "POST",
            "/rest/v1/bots?on_conflict=user_id,bot_id",
            Some(&session.access_token),
            Some(Value::Array(rows)),
            Some("resolution=merge-duplicates,return=minimal"),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_challenge_is_the_url_safe_sha256_of_the_verifier() {
        let (verifier, challenge) = pkce();
        assert_eq!(
            challenge,
            URL_SAFE.encode(Sha256::digest(verifier.as_bytes()))
        );
        assert!(verifier.len() >= 43);
        assert!(!challenge.contains(['+', '/', '=']));
    }

    #[test]
    fn a_session_reads_the_supabase_token_answer() {
        let value = json!({ "access_token": "a", "refresh_token": "r", "expires_at": 99, "user": { "id": "u", "email": "abc@example.com",
            "user_metadata": { "name": "Sam Lee", "picture": "https://example.com/p.png" } } });
        let session = session_from(&value).unwrap();
        assert_eq!(
            (
                session.user_id.as_str(),
                session.email.as_str(),
                session.expires_at
            ),
            ("u", "abc@example.com", 99)
        );
        assert_eq!(
            (session.name.as_deref(), session.avatar_url.as_deref()),
            (Some("Sam Lee"), Some("https://example.com/p.png"))
        );
    }

    #[test]
    fn the_callback_skips_the_favicon_and_reports_a_refusal() {
        use std::io::Read;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let browser = std::thread::spawn(move || {
            let mut pages = Vec::new();
            for path in [
                "/favicon.ico",
                "/auth/callback?error_description=Access+denied",
            ] {
                let mut stream = std::net::TcpStream::connect(address).unwrap();
                write!(stream, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
                let mut page = String::new();
                stream.read_to_string(&mut page).unwrap();
                pages.push(page);
            }
            pages
        });
        let error = finish(listener, "verifier").unwrap_err();
        assert_eq!(error.to_string(), "Access denied");
        let pages = browser.join().unwrap();
        assert!(pages[0].starts_with("HTTP/1.1 404"));
        assert!(pages[1].contains("could not sign you in"));
    }

    #[test]
    fn only_known_providers_get_a_sign_in_page() {
        assert!(provider_url("github", "x").is_err());
    }
}
