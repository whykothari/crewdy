//! The apps that a person can connect with one click. An app source is a git repository or a folder with apps in the
//! open Agent Plugins format 1.0. Crewdy reads the card of an app from its own extension file, or from the one of Nod
//! (Apache-2.0), which has the same fields.

use crate::api::Crewdy;
use crate::apps::{self, Entry, FROM_SOURCE, Server, TOKEN};
use crate::connect::CONNECTED;
use crate::db::Db;
use crate::harness::plain_command;
use crate::{Result, data_dir, harness, web};
use base64::Engine as _;
use crewdy_protocol::{App, AppSource, CatalogApp};
use rusqlite::params;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::thread;
use std::time::{Duration, Instant};

const MANIFEST: &str = "plugin.json";
const SCHEMA: &str = "https://agent-plugins.org/schemas/1.";
/// The extensions with the card of an app, best first.
const CARDS: [&str; 2] = ["com.whykothari.crewdy", "io.n8n.nod"];
/// How deep below the source an app can be, such as `src/apps/linear`.
const DEPTH: usize = 3;
const APPS: usize = 300;
const FILE_LIMIT: u64 = 256 * 1024;
const TEXT_LIMIT: usize = 300;
const GIT_LIMIT: Duration = Duration::from_secs(5 * 60);

/// A file or a folder in an app. A path or a link that leaves the app gives none.
pub(crate) fn inside(root: &Path, relative: &str) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    root.join(relative).canonicalize().ok().filter(|path| path.starts_with(&root))
}

fn read_json(root: &Path, relative: &str) -> Option<Value> {
    let path = inside(root, relative).filter(|path| path.metadata().is_ok_and(|file| file.len() <= FILE_LIMIT))?;
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// An image as a data URL. The window shows it as a picture only, so nothing in it can run.
fn icon(root: &Path, relative: &str) -> Option<String> {
    let path = inside(root, relative).filter(|path| path.metadata().is_ok_and(|file| file.len() <= FILE_LIMIT))?;
    let kind = match path.extension()?.to_str()? {
        "png" => "png",
        "svg" => "svg+xml",
        "webp" => "webp",
        "jpg" | "jpeg" => "jpeg",
        _ => return None,
    };
    Some(format!("data:image/{kind};base64,{}", base64::prelude::BASE64_STANDARD.encode(std::fs::read(path).ok()?)))
}

fn text(value: &Value, name: &str) -> String {
    value[name].as_str().unwrap_or_default().chars().take(TEXT_LIMIT).collect()
}

pub fn texts(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(|text| Some(text.as_str()?.into())).collect()
}

/// One server of an `mcp.json`, or of the setup of another agent. With `all_secret`, Crewdy copies no value of a header
/// or an environment name, only the names, and the person types the values again.
pub fn read_server(entry: &Value, all_secret: bool) -> Result<Server> {
    let kind = entry["type"].as_str().unwrap_or(if entry["url"].is_string() { "http" } else { "stdio" });
    let own = |value: &str| !value.replace("${PLUGIN_ROOT}", "").replace("${PLUGIN_DATA}", "").contains("${");
    let named = |field: &str| entry[field].as_object().cloned().unwrap_or_else(Map::new);
    let mut server = Server::default();
    let (field, is_web) = match kind {
        "stdio" => ("env", false),
        "http" | "streamable-http" => ("headers", true),
        other => return Err(format!("Crewdy does not know the server type {other}").into()),
    };
    for (name, value) in named(field) {
        let value = value.as_str().ok_or_else(|| format!("{name} is not a text"))?.to_string();
        if own(&value) && !all_secret {
            if is_web { &mut server.headers } else { &mut server.env }.insert(name, value);
        } else if is_web && name.eq_ignore_ascii_case("authorization") {
            server.secrets.push(TOKEN.into());
        } else {
            server.secrets.push(name);
        }
    }
    if is_web {
        server.url = entry["url"].as_str().ok_or("The server has no address")?.into();
        web::check(&server.url)?;
        return Ok(server);
    }
    server.command = entry["command"].as_str().filter(|command| !command.is_empty()).ok_or("The server has no command")?.into();
    server.args = texts(&entry["args"]);
    server.cwd = entry["cwd"].as_str().unwrap_or_default().into();
    if !std::iter::once(&server.command).chain(&server.args).all(|word| own(word)) {
        return Err("The command needs a value that Crewdy does not have".into());
    }
    Ok(server)
}

/// The card of the app in a folder, and its servers. A server that Crewdy cannot read leaves out only itself.
fn read_app(root: &Path) -> Result<(CatalogApp, Vec<(String, Server)>)> {
    let about = read_json(root, MANIFEST).ok_or("plugin.json is not a readable JSON file")?;
    if !about["$schema"].as_str().is_some_and(|schema| schema.starts_with(SCHEMA)) {
        return Err("This app is not in the Agent Plugins format 1".into());
    }
    let name = text(&about, "name");
    if name.is_empty() {
        return Err("plugin.json has no name".into());
    }
    let card = CARDS.iter().find_map(|space| read_json(root, about["extensions"][space]["app"].as_str()?)).unwrap_or_default();
    let (mut servers, mut problems) = (Vec::new(), Vec::new());
    let known = read_json(root, "mcp.json").unwrap_or_default();
    for (key, entry) in known["mcpServers"].as_object().into_iter().flatten() {
        let server = read_server(entry, false).and_then(|mut server| {
            let folder = inside(root, &server.cwd).filter(|folder| folder.is_dir());
            if server.is_local() {
                folder.ok_or("Its folder is outside the app")?;
                server.root = root.canonicalize()?.display().to_string();
                // The app has no ID yet, and any name gives the same answer.
                server.stays_inside("new")?;
            }
            if card["connection"]["server"] == *key {
                server.scopes = texts(&card["connection"]["scopes"]);
            }
            Ok(server)
        });
        match server {
            Ok(server) => servers.push((key.clone(), server)),
            Err(error) => problems.push(format!("{key}: {error}")),
        }
    }
    if servers.is_empty() && problems.is_empty() {
        problems.push("This app has no server".into());
    }
    let shown = text(&card, "displayName");
    let app = CatalogApp {
        name: if shown.is_empty() { name } else { shown },
        description: text(&about, "description"),
        icon: icon(root, card["icon"].as_str().unwrap_or("assets/icon.png")).unwrap_or_default(),
        categories: texts(&card["categories"]),
        keywords: texts(&about["keywords"]),
        prompts: texts(&card["prompts"]),
        requirements: texts(&card["requirements"]),
        limitations: texts(&card["limitations"]),
        local: servers.iter().any(|(_, server)| server.is_local()),
        places: servers.iter().map(|(_, server)| server.place()).collect(),
        problem: problems.join(". "),
        ..CatalogApp::default()
    };
    Ok((app, servers))
}

/// The folders with an app, below the root of a source.
fn find_apps(folder: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    if found.len() >= APPS {
        return;
    }
    if folder.join(MANIFEST).is_file() {
        return found.push(folder.into());
    }
    let mut folders: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?).filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())))
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.') && entry.file_name() != "node_modules")
        .map(|entry| entry.path())
        .collect();
    folders.sort();
    if depth > 0 {
        folders.iter().for_each(|folder| find_apps(folder, depth - 1, found));
    }
}

fn is_git(place: &str) -> bool {
    place.contains("://")
}

/// The folder of a source on this computer.
fn folder_of(source: &AppSource) -> PathBuf {
    if is_git(&source.place) { data_dir().join("app-sources").join(source.id.to_string()) } else { PathBuf::from(&source.place) }
}

pub fn sources(db: &Db) -> Result<Vec<AppSource>> {
    let conn = db.conn();
    let mut query = conn.prepare("SELECT id, place, commit_id, problem FROM app_sources ORDER BY id")?;
    let sources = query.query_map([], |row| {
        Ok(AppSource { id: row.get(0)?, place: row.get(1)?, commit: row.get(2)?, problem: row.get(3)? })
    })?;
    Ok(sources.collect::<rusqlite::Result<_>>()?)
}

/// The commit of the git source with this app folder, or an empty text for another folder.
pub fn commit_of(db: &Db, root: &str) -> Result<String> {
    let holds = |source: &AppSource| is_git(&source.place) && folder_of(source).canonicalize().is_ok_and(|folder| Path::new(root).starts_with(folder));
    Ok(sources(db)?.into_iter().find(holds).map(|source| source.commit).unwrap_or_default())
}

fn source(db: &Db, id: i64) -> Result<AppSource> {
    Ok(sources(db)?.into_iter().find(|source| source.id == id).ok_or("Crewdy has no such app source")?)
}

/// Runs git with no question, no hook, and no other way out than https. Returns its output.
fn git(args: &[&str]) -> Result<String> {
    let program = harness::find_program("git").ok_or("Install git first. Crewdy gets app sources with it.")?;
    let mut child = plain_command(&program)
        .args(["-c", "http.lowSpeedLimit=1000", "-c", "http.lowSpeedTime=30"])
        .args(["-c", "core.hooksPath=/dev/null", "-c", "protocol.allow=never", "-c", "protocol.https.allow=always"])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let start = Instant::now();
    // With --quiet, git writes less than a pipe holds, so it cannot wait for a reader.
    while child.try_wait()?.is_none() {
        if start.elapsed() > GIT_LIMIT {
            child.kill()?;
            child.wait()?;
            return Err("The app source took too long to answer".into());
        }
        thread::sleep(Duration::from_millis(50));
    }
    let output = child.wait_with_output()?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().into());
    }
    let why = String::from_utf8_lossy(&output.stderr);
    Err(why.lines().last().unwrap_or("git failed").trim_start_matches("fatal: ").to_string().into())
}

/// Gets the newest version of a git source. The old one stays until the new one is complete.
fn fetch(source: &AppSource) -> Result<String> {
    let folder = folder_of(source);
    let (new, path) = (folder.with_extension("new"), |path: &Path| path.display().to_string());
    if new.exists() {
        std::fs::remove_dir_all(&new)?;
    }
    std::fs::create_dir_all(new.parent().ok_or("no folder")?)?;
    git(&["clone", "--quiet", "--depth", "1", "--no-recurse-submodules", "--", &source.place, &path(&new)])?;
    let commit = git(&["-C", &path(&new), "rev-parse", "HEAD"])?;
    if commit == source.commit && folder.exists() {
        // An open app works in the old folder, so it stays.
        std::fs::remove_dir_all(new)?;
        return Ok(commit);
    }
    if folder.exists() {
        std::fs::remove_dir_all(&folder)?;
    }
    std::fs::rename(new, folder)?;
    Ok(commit)
}

/// The apps of every source, by name.
pub fn list(db: &Db, connected: &[Entry]) -> Result<Vec<CatalogApp>> {
    let mut all = Vec::new();
    for source in sources(db)? {
        let root = folder_of(&source);
        let mut folders = Vec::new();
        find_apps(&root, DEPTH, &mut folders);
        for folder in folders {
            let place = folder.strip_prefix(&root).unwrap_or(Path::new("")).display().to_string();
            let app = read_app(&folder).map(|(app, _)| app).unwrap_or_else(|error| CatalogApp {
                name: if place.is_empty() { source.place.clone() } else { place.clone() },
                problem: error.to_string(),
                ..CatalogApp::default()
            });
            let from = origin_text(&source, &place);
            let ids = connected.iter().filter(|entry| entry.app.source == from).map(|entry| entry.app.id.clone()).collect();
            all.push(CatalogApp { source: source.id, folder: place, connected: ids, ..app });
        }
    }
    all.sort_by_key(|app| app.name.to_lowercase());
    Ok(all)
}

/// What a connected app shows as its source.
fn origin_text(source: &AppSource, folder: &str) -> String {
    if folder.is_empty() { source.place.clone() } else { format!("{}, {folder}", source.place) }
}

impl Crewdy {
    pub(crate) fn add_app_source(&self, place: &str) -> Result<()> {
        let mut place = place.trim().to_string();
        if is_git(&place) {
            if web::check(&place)?.is_local() {
                return Err("Use the https address of a git repository, or a folder".into());
            }
        } else {
            if let Some(rest) = place.strip_prefix("~/") {
                place = std::env::home_dir().unwrap_or_default().join(rest).display().to_string();
            }
            let folder = Path::new(&place).canonicalize().map_err(|_| "This computer has no such folder")?;
            if !folder.is_dir() {
                return Err("Pick a folder, not a file".into());
            }
            place = folder.display().to_string();
        }
        let id = {
            let conn = self.db.conn();
            conn.execute("INSERT INTO app_sources (place) VALUES (?)", [&place]).map_err(|_| "You have this app source already")?;
            conn.last_insert_rowid()
        };
        // A source that never worked is of no use, so the person sees the error and can type it again.
        if let Err(error) = self.refresh_app_source(id) {
            self.db.conn().execute("DELETE FROM app_sources WHERE id = ?", [id])?;
            return Err(error);
        }
        Ok(())
    }

    fn refresh_app_source(&self, id: i64) -> Result<()> {
        let source = source(&self.db, id)?;
        if is_git(&source.place) {
            let commit = fetch(&source)?;
            self.db.conn().execute("UPDATE app_sources SET commit_id = ?, problem = '' WHERE id = ?", params![commit, id])?;
        }
        self.changed();
        Ok(())
    }

    /// Gets every git source again. An app whose code changed asks for a new yes at its next start.
    pub(crate) fn refresh_app_sources(&self) -> Result<()> {
        for source in sources(&self.db)? {
            if let Err(error) = self.refresh_app_source(source.id) {
                self.db.conn().execute("UPDATE app_sources SET problem = ? WHERE id = ?", params![error.to_string(), source.id])?;
            }
        }
        // A changed app closes and waits for the person at once. The others go on.
        for entry in apps::list(&self.db)?.iter().filter(|entry| entry.app.state == CONNECTED && !entry.server.root.is_empty()) {
            if let Some((state, problem)) = self.blocked(entry)? {
                self.connections.close(&entry.app.id);
                apps::set_state(&self.db, &entry.app.id, state, &problem)?;
            }
        }
        self.changed();
        Ok(())
    }

    /// Removes a source. A connected app on the web stays, and one whose code was in the source goes with it.
    pub(crate) fn remove_app_source(&self, id: i64) -> Result<()> {
        let source = source(&self.db, id)?;
        let folder = folder_of(&source);
        if is_git(&source.place) {
            for entry in apps::list(&self.db)?.iter().filter(|entry| entry.server.is_local()) {
                if folder.canonicalize().is_ok_and(|folder| Path::new(&entry.server.root).starts_with(folder)) {
                    self.remove_connection(&entry.app.id)?;
                }
            }
            if folder.exists() {
                std::fs::remove_dir_all(&folder)?;
            }
        }
        self.db.conn().execute("DELETE FROM app_sources WHERE id = ?", [id])?;
        self.changed();
        Ok(())
    }

    /// Connects each server of an app from a source.
    pub(crate) fn connect_app(&self, id: i64, folder: &str) -> Result<Vec<App>> {
        let source = source(&self.db, id)?;
        let root = inside(&folder_of(&source), folder).ok_or("This source has no such app any more")?;
        let (card, servers) = read_app(&root)?;
        if servers.is_empty() {
            return Err(card.problem.into());
        }
        let from = origin_text(&source, folder);
        if apps::list(&self.db)?.iter().any(|entry| entry.app.source == from) {
            return Err("This app is connected already".into());
        }
        let one = servers.len() == 1;
        let mut connected = Vec::new();
        for (key, server) in servers {
            let name = if one { card.name.clone() } else { format!("{} {key}", card.name) };
            let app = App { name, description: card.description.clone(), icon: card.icon.clone(), source: from.clone(), ..App::default() };
            let id = apps::add(&self.db, &Entry { app, server, origin: FROM_SOURCE.into(), ..Entry::default() })?;
            connected.push(self.connect(&id)?);
        }
        Ok(connected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn an_app_of_nod_shows_its_card() {
        let root = std::env::temp_dir().join(format!("crewdy-catalog-{}", std::process::id()));
        let app = root.join("src/apps/linear");
        // The files of the Linear app in https://github.com/n8n-io/nod, cut to what Crewdy reads.
        write(&app, MANIFEST, r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/plugin.schema.json","name":"linear","description":"Find issues.","extensions":{"io.n8n.nod":{"app":"./io.n8n.nod/app.json"},"other":{}}}"#);
        write(&app, "io.n8n.nod/app.json", r#"{"displayName":"Linear","icon":"./io.n8n.nod/icon.svg","categories":["Project management"],"connection":{"server":"linear","scopes":["read","write"]},"prompts":["Find issues"]}"#);
        write(&app, "io.n8n.nod/icon.svg", "<svg/>");
        write(&app, "mcp.json", r#"{"mcpServers":{"linear":{"type":"streamable-http","url":"https://mcp.linear.app/mcp"},"old":{"type":"sse","url":"https://a.example"},"out":{"command":"node","cwd":"../.."},"far":{"command":"../x"}}}"#);
        write(&root, "src/apps/bad/plugin.json", "{");
        let mut found = Vec::new();
        find_apps(&root, DEPTH, &mut found);
        assert_eq!(found, [root.join("src/apps/bad"), app.clone()]);
        assert!(read_app(&found[0]).is_err());
        let (card, servers) = read_app(&app).unwrap();
        assert_eq!((card.name.as_str(), card.prompts.len(), card.local), ("Linear", 1, false));
        assert_eq!(card.icon, "data:image/svg+xml;base64,PHN2Zy8+");
        assert_eq!((servers.len(), servers[0].1.scopes.len()), (1, 2));
        assert!(card.problem.contains("old: Crewdy does not know") && card.problem.contains("out: Its folder") && card.problem.contains("far: Its command"), "{}", card.problem);
        assert!(inside(&app, "../bad/plugin.json").is_none() && inside(&app, "/etc/hosts").is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_server_names_the_values_that_the_person_types() {
        let local = json!({"command": "node", "args": ["${PLUGIN_ROOT}/a.js"], "env": {"KEY": "${KEY}", "MODE": "fast", "DIR": "${PLUGIN_DATA}"}});
        let server = read_server(&local, false).unwrap();
        assert_eq!((server.secrets, server.env.len()), (vec!["KEY".to_string()], 2));
        let copied = read_server(&local, true).unwrap();
        assert_eq!((copied.secrets.len(), copied.env.len()), (3, 0));
        let web = json!({"url": "https://a.example/mcp", "headers": {"Authorization": "Bearer ${T}", "X-A": "1"}});
        let server = read_server(&web, false).unwrap();
        assert_eq!((server.secrets, server.headers.len()), (vec![TOKEN.to_string()], 1));
        for bad in [json!({}), json!({"url": "http://a.example"}), json!({"command": "x", "args": ["${HOME}"]})] {
            assert!(read_server(&bad, false).is_err(), "{bad}");
        }
    }
}
