//! Starts the apps, signs the person in, and keeps each app open while bots use it. An app that runs on this computer
//! starts only when the person approved its command and its code as they are now.

use crate::api::Crewdy;
use crate::apps::{self, Entry, Server, TOKEN};
use crate::fetch::Address;
use crate::gateway::SIGNED_IN;
use crate::harness::{Stop, find_program, plain_command};
use crate::mcp::{Client, Error, STOPPED};
use crate::redact::redact;
use crate::secrets::{self, Secrets};
use crate::signin::{self, Pending};
use crate::state::State;
use crate::{Result, approvals, catalog, only_mine, state_path, web};
use crewdy_protocol::App;
use std::collections::HashMap;
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

/// An app that no bot used for this long closes.
const IDLE: Duration = Duration::from_secs(10 * 60);
const TRIES: usize = 3;
pub const CONNECTED: &str = "connected";
const APPROVE: &str = "approve";
const NEEDS_SECRETS: &str = "secrets";
const SIGN_IN: &str = "sign_in";
const FAILED: &str = "failed";
const KEY_IN_TEXT: &str = "Leave the key out of this text. Name it in the field for keys, and Crewdy asks for its value there.";

type Slot = Arc<Mutex<Option<(Client, Instant)>>>;

/// The apps that are open now, and the sign-ins that wait for the person.
#[derive(Default)]
pub struct Connections {
    open: Mutex<HashMap<String, Slot>>,
    pending: Mutex<Vec<Pending>>,
    /// The app and the state of each sign-in whose answer from the browser is in work.
    finishing: Mutex<Vec<(String, String)>>,
    /// What each app said when it asked for a sign-in.
    asked: Mutex<HashMap<String, String>>,
}

fn hold(slot: &Slot) -> MutexGuard<'_, Option<(Client, Instant)>> {
    // A crash in one call leaves nothing half done in the slot.
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Connections {
    fn slot(&self, app: &str) -> Slot {
        self.open.lock().unwrap().entry(app.into()).or_default().clone()
    }

    /// The sign-in that an answer from the browser belongs to. It is in work from here on.
    fn take_sign_in(&self, state: &str) -> Option<Pending> {
        let mut all = self.pending.lock().unwrap();
        let pending = all.iter().position(|pending| pending.is_for(state)).map(|at| all.remove(at))?;
        self.finishing.lock().unwrap().push((pending.app.clone(), pending.state.clone()));
        Some(pending)
    }

    fn stop_sign_in(&self, app: &str) {
        self.pending.lock().unwrap().retain(|pending| pending.app != app);
        self.finishing.lock().unwrap().retain(|(known, _)| known != app);
    }

    /// Ends the work on a sign-in, and saves only when nobody stopped it. A stop waits for a save that runs.
    fn finish_sign_in(&self, state: &str, save: impl FnOnce() -> Result<()>) -> Result<bool> {
        let mut all = self.finishing.lock().unwrap();
        let Some(at) = all.iter().position(|(_, known)| known == state) else {
            return Ok(false);
        };
        all.remove(at);
        save().map(|()| true)
    }

    /// Closes an app. A call that runs now ends first.
    pub fn close(&self, app: &str) {
        self.open.lock().unwrap().remove(app);
    }

    pub fn close_all(&self) {
        self.open.lock().unwrap().clear();
    }

    pub fn close_idle(&self) {
        self.open.lock().unwrap().retain(|_, slot| match slot.try_lock() {
            Ok(client) => client.as_ref().is_some_and(|(_, used)| used.elapsed() < IDLE),
            Err(TryLockError::WouldBlock) => true,
            Err(TryLockError::Poisoned(_)) => false,
        });
    }
}

/// The words of a command that the person typed, with `'…'`, `"…"`, and `\`. No shell runs it.
fn words(text: &str) -> Result<Vec<String>> {
    let (mut words, mut word, mut quote, mut escaped) = (Vec::new(), None::<String>, None, false);
    for c in text.trim().chars() {
        match (c, quote) {
            _ if escaped => {
                word.get_or_insert_default().push(c);
                escaped = false;
            }
            ('\\', None | Some('"')) => escaped = true,
            (_, Some(mark)) if c == mark => quote = None,
            ('"' | '\'', None) => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            (_, None) if c.is_whitespace() => words.extend(word.take()),
            _ => word.get_or_insert_default().push(c),
        }
    }
    if quote.is_some() || escaped {
        return Err("The command has a quote with no end".into());
    }
    words.extend(word);
    Ok(words)
}

/// True for the name of a header or an environment variable.
fn is_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
}

/// Reads what the person typed for a new app: a web address or a command.
fn server_from(place: &str, secrets: Vec<String>) -> Result<Server> {
    let place = place.trim();
    let secrets: Vec<String> = secrets.iter().map(|name| name.trim().to_string()).filter(|name| !name.is_empty()).collect();
    if !secrets.iter().all(|name| is_name(name)) {
        return Err("Use only letters, digits, - and _ for the name of a key".into());
    }
    if redact(place) != place {
        return Err(KEY_IN_TEXT.into());
    }
    if ["http://", "https://"].iter().any(|start| place.starts_with(start)) {
        web::check(place)?;
        let server = Server { url: place.into(), secrets, ..Server::default() };
        return if server.holds_key() { Err(KEY_IN_TEXT.into()) } else { Ok(server) };
    }
    let mut words = words(place)?;
    let is_env = |word: &String| word.split_once('=').is_some_and(|(name, _)| is_name(name));
    let first = words.iter().position(|word| !is_env(word)).ok_or("Type a web address or a command")?;
    let env = words.drain(..first).filter_map(|word| word.split_once('=').map(|(name, value)| (name.into(), value.into()))).collect();
    let command = words.remove(0);
    if command.contains("://") {
        return Err("An address starts with https://".into());
    }
    let server = Server { command, args: words, env, secrets, ..Server::default() };
    if server.holds_key() { Err(KEY_IN_TEXT.into()) } else { Ok(server) }
}

/// The program of a local app, ready to start.
fn command(entry: &Entry, secrets: &Secrets) -> Result<Command> {
    let server = &entry.server;
    let filled = |text: &str| server.filled(text, &entry.app.id);
    let name = filled(&server.command);
    let program = if name.contains('/') {
        server.folder(&entry.app.id).join(&name)
    } else {
        find_program(&name).ok_or_else(|| format!("This computer has no program {name}. Install it first."))?
    };
    let mut command = plain_command(&program);
    command.args(server.args.iter().map(|arg| filled(arg)));
    command.envs(server.env.iter().map(|(name, value)| (name, filled(value))));
    command.envs(&secrets.values);
    command.env("PLUGIN_ROOT", &server.root).env("PLUGIN_DATA", server.data(&entry.app.id));
    Ok(command)
}

fn headers(server: &Server, secrets: &Secrets) -> Vec<(String, String)> {
    let mut headers: Vec<(String, String)> = server.headers.clone().into_iter().collect();
    for (name, value) in &secrets.values {
        headers.push(if name == TOKEN { ("Authorization".into(), format!("Bearer {value}")) } else { (name.clone(), value.clone()) });
    }
    if let Some(tokens) = &secrets.tokens {
        headers.push(("Authorization".into(), format!("Bearer {}", tokens.access)));
    }
    headers
}

fn is_local_address(url: &str) -> bool {
    Address::parse(url).is_ok_and(|address| address.is_local())
}

impl Crewdy {
    /// Opens an app and reads its tools again.
    fn open_app(&self, entry: &Entry, secrets: &Secrets) -> std::result::Result<Client, Error> {
        let (id, server) = (&entry.app.id, &entry.server);
        let mut client = if server.is_local() {
            let folder = server.folder(id);
            for folder in [&server.data(id), &folder] {
                std::fs::create_dir_all(folder)?;
            }
            only_mine(&server.data(id))?;
            Client::local(command(entry, secrets)?, &folder)?
        } else {
            Client::web(&server.url, headers(server, secrets))?
        };
        apps::save_tools(&self.db, id, &client.tools()?)?;
        Ok(client)
    }

    fn fingerprint(&self, entry: &Entry) -> Result<String> {
        entry.server.fingerprint(&entry.app.id, &catalog::commit_of(&self.db, &entry.server.root)?)
    }

    /// Why an app cannot open now, as its state and its problem. None when it can.
    pub(crate) fn blocked(&self, entry: &Entry) -> Result<Option<(&'static str, String)>> {
        if entry.app.secrets.iter().any(|name| !entry.app.saved.contains(name)) {
            return Ok(Some((NEEDS_SECRETS, String::new())));
        }
        if !entry.server.is_local() {
            return Ok(None);
        }
        Ok(match self.fingerprint(entry) {
            Ok(now) if now == entry.approved => None,
            Ok(_) if entry.approved.is_empty() => Some((APPROVE, String::new())),
            Ok(_) => Some((APPROVE, "The command or the code of this app changed. Look at it again.".into())),
            Err(error) => Some((FAILED, error.to_string())),
        })
    }

    /// Runs `work` with an open app. Opens it first when that is needed, and saves the state of the app.
    pub(crate) fn with_app<T>(&self, id: &str, stop: &Stop, work: impl Fn(&mut Client) -> std::result::Result<T, Error>) -> Result<T> {
        let slot = self.connections.slot(id);
        let mut open = hold(&slot);
        // Another call can hold the app for minutes, and the turn can end in that time.
        if stop.is_stopped() {
            return Err(STOPPED.into());
        }
        let entry = apps::get(&self.db, id)?;
        let mut refreshed = false;
        for _ in 0..TRIES {
            let result = if let Some((client, used)) = open.as_mut() {
                *used = Instant::now();
                work(client)
            } else {
                if let Some((state, problem)) = self.blocked(&entry)? {
                    apps::set_state(&self.db, id, state, &problem)?;
                    return Err(format!("{} waits for the person in Settings, Apps", entry.app.name).into());
                }
                let mut secrets = secrets::load(id)?;
                if secrets.tokens.as_ref().is_some_and(signin::Tokens::ends_soon) {
                    refreshed = self.refresh(&entry, &mut secrets)?;
                }
                self.open_app(&entry, &secrets).and_then(|client| {
                    apps::set_state(&self.db, id, CONNECTED, "")?;
                    work(&mut open.insert((client, Instant::now())).0)
                })
            };
            match result {
                Ok(done) => return Ok(done),
                Err(Error::Gone) => *open = None,
                Err(Error::SignIn(header)) => {
                    *open = None;
                    let mut secrets = secrets::load(id)?;
                    refreshed = !refreshed && self.refresh(&entry, &mut secrets)?;
                    if !refreshed {
                        self.connections.asked.lock().unwrap().insert(id.into(), header);
                        let problem = if secrets.values.is_empty() { "" } else { "The app did not take the saved key or token." };
                        apps::set_state(&self.db, id, SIGN_IN, problem)?;
                        return Err(format!("The person must sign in to {} in Settings, Apps", entry.app.name).into());
                    }
                }
                Err(Error::Failed(why)) => {
                    // An app that never opened is broken. A call that failed says nothing about the app.
                    if open.is_none() {
                        apps::set_state(&self.db, id, FAILED, &why)?;
                    } else if entry.server.is_local() {
                        // Its program can be in the middle of the old call, so the next call gets a new one.
                        *open = None;
                    }
                    return Err(why.into());
                }
            }
        }
        Err(format!("{} closed again and again", entry.app.name).into())
    }

    /// Gets new tokens for an app. False when the person must sign in again.
    fn refresh(&self, entry: &Entry, secrets: &mut Secrets) -> Result<bool> {
        let local = is_local_address(&entry.server.url);
        let Some(tokens) = secrets.tokens.as_ref().and_then(|tokens| signin::refresh(tokens, local)) else {
            return Ok(false);
        };
        secrets.tokens = Some(tokens);
        secrets::save(&entry.app.id, secrets)?;
        Ok(true)
    }

    /// Opens an app for the first time, or again. What the person must do next is in the state of the app.
    pub(crate) fn connect(&self, id: &str) -> Result<App> {
        self.connections.close(id);
        let _ = self.with_app(id, &Stop::default(), |_| Ok(()));
        self.changed();
        Ok(apps::get(&self.db, id)?.app)
    }

    pub(crate) fn add_connection(&self, name: &str, place: &str, secrets: Vec<String>) -> Result<App> {
        let app = App { name: name.into(), ..App::default() };
        let id = apps::add(&self.db, &Entry { app, server: server_from(place, secrets)?, ..Entry::default() })?;
        self.connect(&id)
    }

    /// The person approves the command of a local app that they saw. `place` is that command, so a change in between does
    /// not count as approved.
    pub(crate) fn approve_app(&self, id: &str, place: &str) -> Result<App> {
        let entry = apps::get(&self.db, id)?;
        if entry.app.place != place {
            return Err("The command changed. Look at it again.".into());
        }
        apps::set_approved(&self.db, id, &self.fingerprint(&entry)?)?;
        self.connect(id)
    }

    /// Saves a key or a token that the person typed. An empty value deletes it.
    pub(crate) fn set_app_secret(&self, id: &str, name: &str, value: &str) -> Result<App> {
        let mut entry = apps::get(&self.db, id)?;
        let is_token = name == TOKEN && !entry.server.is_local();
        if !entry.server.secrets.iter().any(|known| known == name) {
            if !is_token {
                return Err("This app needs no such key".into());
            }
            entry.server.secrets.push(TOKEN.into());
        }
        let mut secrets = secrets::load(id)?;
        let value = value.trim();
        if value.is_empty() {
            secrets.values.remove(name);
            entry.server.secrets.retain(|known| known != TOKEN || !is_token);
        } else {
            secrets.values.insert(name.into(), value.into());
        }
        if is_token {
            secrets.tokens = None;
        }
        secrets::save(id, &secrets)?;
        apps::set_secrets(&self.db, &entry, &secrets.values.keys().cloned().collect::<Vec<_>>())?;
        self.connect(id)
    }

    /// Removes an app with its keys and tokens.
    pub(crate) fn remove_connection(&self, id: &str) -> Result<()> {
        apps::get(&self.db, id)?;
        // The keys go first, so an error here never leaves them behind with no app.
        secrets::remove(id)?;
        approvals::remove_rules_of_app(&self.db, id)?;
        apps::remove(&self.db, id)?;
        self.connections.close(id);
        self.changed();
        Ok(())
    }

    /// Lets a bot use an app, or not. It counts from the next call, also in a turn that runs now.
    pub(crate) fn set_app_bot(&self, id: &str, bot: &str, on: bool) -> Result<()> {
        State::load(&state_path())?.bot(bot).ok_or("This bot is not in your crew")?;
        let app = apps::get(&self.db, id)?.app;
        apps::set_bots(&self.db, id, &apps::switched(&app.bots, bot, on))?;
        self.changed();
        Ok(())
    }

    /// Opens the app's own sign-in page in the browser.
    pub(crate) fn sign_in(&self, id: &str) -> Result<()> {
        let entry = apps::get(&self.db, id)?;
        if entry.server.is_local() {
            return Err("This app has no sign-in".into());
        }
        // The old problem says nothing about this try.
        apps::set_state(&self.db, id, &entry.app.state, "")?;
        self.changed();
        let header = self.connections.asked.lock().unwrap().get(id).cloned().unwrap_or_default();
        let pending = signin::start(id, &entry.server.url, &header, &entry.server.scopes, &self.gateway.address(SIGNED_IN)?);
        let pending = pending.inspect_err(|error| {
            let _ = apps::set_state(&self.db, id, SIGN_IN, &error.to_string());
            self.changed();
        })?;
        let url = pending.url.clone();
        self.connections.stop_sign_in(id);
        {
            let mut all = self.connections.pending.lock().unwrap();
            all.retain(Pending::is_open);
            all.push(pending);
        }
        self.host.open(&url)?;
        Ok(())
    }

    /// The person does not go on with a sign-in, so an answer of the browser comes too late, also one that is in work.
    pub(crate) fn stop_sign_in(&self, id: &str) {
        self.connections.stop_sign_in(id);
    }

    /// The browser came back from a sign-in page with this query. Returns the line that the person sees there.
    pub fn signed_in(&self, query: &str) -> String {
        let answer = web::read_query(query);
        let state = answer.iter().find(|(name, _)| name == "state").map_or("", |(_, value)| value);
        let Some(pending) = self.connections.take_sign_in(state) else {
            return "This sign-in is too old. Start it again in Crewdy.".into();
        };
        let id = pending.app.clone();
        let tokens = signin::finish(pending, &answer);
        let saved = self.connections.finish_sign_in(state, || {
            let mut secrets = secrets::load(&id)?;
            secrets.tokens = Some(tokens?);
            secrets::save(&id, &secrets)
        });
        if matches!(saved, Ok(false)) {
            return "You stopped this sign-in in Crewdy. Nothing was saved.".into();
        }
        match saved.and_then(|_| self.connect(&id)) {
            Ok(app) if app.state == CONNECTED => format!("{} is connected. You can close this page.", app.name),
            Ok(app) => format!("{} did not connect: {}", app.name, app.problem),
            Err(error) => {
                let _ = apps::set_state(&self.db, &id, SIGN_IN, &error.to_string());
                self.changed();
                format!("The sign-in did not work: {error}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stopped_sign_in_saves_nothing_also_when_its_answer_is_in_work() {
        let connections = Connections::default();
        let waits = |app: &str, state: &str| connections.pending.lock().unwrap().push(Pending::for_test(app, state));
        let saves = std::cell::Cell::new(0);
        let save = || {
            saves.set(saves.get() + 1);
            Ok(())
        };
        waits("a", "s1");
        connections.stop_sign_in("a");
        assert!(connections.take_sign_in("s1").is_none());
        for (app, state) in [("a", "s2"), ("b", "s3")] {
            waits(app, state);
            assert_eq!(connections.take_sign_in(state).unwrap().app, app);
        }
        connections.stop_sign_in("a");
        assert!(!connections.finish_sign_in("s2", save).unwrap() && saves.get() == 0);
        assert!(connections.finish_sign_in("s3", save).unwrap() && saves.get() == 1);
        assert!(!connections.finish_sign_in("s3", save).unwrap());
    }

    #[test]
    fn a_typed_app_is_an_address_or_a_command() {
        let web = server_from(" https://a.example/mcp ", vec!["X-Key".into(), " ".into()]).unwrap();
        assert_eq!((web.url.as_str(), web.secrets), ("https://a.example/mcp", vec!["X-Key".to_string()]));
        let local = server_from("MODE=fast npx -y 'my pkg' --at \"C:\\\\a b\" ''", Vec::new()).unwrap();
        assert_eq!((local.command.as_str(), local.env["MODE"].as_str()), ("npx", "fast"));
        assert_eq!(local.args, ["-y", "my pkg", "--at", "C:\\a b", ""]);
        let proxy = server_from("npx -y mcp-remote https://x.example/sse", Vec::new()).unwrap();
        assert_eq!((proxy.command.as_str(), proxy.args.len(), proxy.is_local()), ("npx", 3, true));
        for bad in ["", "A=b", "http://a.example", "ftp://a.example", "npx 'a", "API_KEY=sk-1234567890abcdefghij npx x", "NOTES_KEY=abc npx x", "https://a.example/9f8a7b6c5d4e3f2a1b0c/mcp"] {
            assert!(server_from(bad, Vec::new()).is_err(), "{bad}");
        }
        assert!(server_from("npx x", vec!["A B".into()]).is_err());
    }

    #[test]
    fn keys_and_tokens_go_in_the_headers() {
        let mut secrets = Secrets::default();
        secrets.values.insert(TOKEN.into(), "t1".into());
        secrets.values.insert("X-Key".into(), "k".into());
        let headers = headers(&Server::default(), &secrets);
        assert_eq!(headers[0], ("Authorization".into(), "Bearer t1".into()));
        assert_eq!(headers[1], ("X-Key".into(), "k".into()));
    }

    #[test]
    fn a_local_app_gets_its_folders_and_its_keys() {
        let server = Server {
            command: "/bin/echo".into(),
            args: vec!["${PLUGIN_ROOT}/a".into()],
            env: [("DATA".to_string(), "${PLUGIN_DATA}".to_string())].into(),
            root: "/apps/x".into(),
            ..Server::default()
        };
        let mut secrets = Secrets::default();
        secrets.values.insert("KEY".into(), "k".into());
        let app = App { id: "x".into(), ..App::default() };
        let command = command(&Entry { app, server, ..Entry::default() }, &secrets).unwrap();
        assert_eq!(command.get_args().collect::<Vec<_>>(), ["/apps/x/a"]);
        let env = |name: &str| command.get_envs().find(|(known, _)| *known == name).and_then(|(_, value)| value?.to_str()).unwrap_or_default();
        assert!(env("DATA").ends_with("plugin-data/x") && env("DATA") == env("PLUGIN_DATA"));
        assert_eq!((env("KEY"), env("PLUGIN_ROOT")), ("k", "/apps/x"));
    }
}
