//! The apps that the person connected, and their tools. Crewdy decides what a tool may do, not the app: a tool of a new
//! app asks the person at each call, and a tool that an app adds later stays hidden until the person looks at it.

use crate::db::Db;
use crate::hash;
use crate::mcp::Tool;
use crate::redact::redact;
use crate::{Result, calls, data_dir, settings};
use crewdy_protocol::{App, AppTool};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The name of the value that Crewdy sends as `Authorization: Bearer`.
pub const TOKEN: &str = "Access token";
/// `Row::origin` of an app from an app source. The origin of an app from the person's own setup is its key there.
pub const FROM_SOURCE: &str = "source";
pub const READ: &str = "read";
pub const WRITE: &str = "write";
const NAME_LIMIT: usize = 60;
const ID_LIMIT: usize = 16;
/// Some agents take 64 characters for a tool with the name of its server, and "mcp__crewdy__" is 13 of them.
const TOOL_LIMIT: usize = 50;
const HASH_LENGTH: usize = 6;
const ABOUT_LIMIT: usize = 1_000;
/// More code than this is too much to check at each start.
const CODE_FILES: usize = 20_000;
const CODE_BYTES: u64 = 300_000_000;

/// How Crewdy reaches an app. It has only the names of its secrets.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Server {
    /// Empty for an app that runs on this computer.
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub cwd: String,
    /// The folder of an app from an app source, or empty.
    pub root: String,
    /// The names of headers or environment names whose value the person types.
    pub secrets: Vec<String>,
    /// What the app asks for at the sign-in.
    pub scopes: Vec<String>,
}

impl Server {
    pub fn is_local(&self) -> bool {
        self.url.is_empty()
    }

    /// What the person approves: the web address, or the whole command.
    pub fn place(&self) -> String {
        if !self.is_local() {
            return self.url.clone();
        }
        let quoted = |word: &String| {
            let plain = !word.is_empty() && word.chars().all(|c| c.is_alphanumeric() || "-_./:@=,+%".contains(c));
            if plain { word.clone() } else { format!("'{}'", word.replace('\'', "'\\''")) }
        };
        let env = self.env.iter().map(|(name, value)| format!("{name}={}", quoted(value)));
        env.chain(std::iter::once(&self.command).chain(&self.args).map(quoted)).collect::<Vec<_>>().join(" ")
    }

    /// The folder where a local app keeps its own data.
    pub fn data(&self, app: &str) -> PathBuf {
        data_dir().join("plugin-data").join(app)
    }

    /// The folder where a local app starts.
    pub fn folder(&self, app: &str) -> PathBuf {
        match (self.root.is_empty(), self.cwd.is_empty()) {
            (true, true) => self.data(app),
            (true, false) => PathBuf::from(&self.cwd),
            (false, _) => Path::new(&self.root).join(&self.cwd),
        }
    }

    /// A hash of the command and of the code that Crewdy can see. When it changes, the person must approve it again.
    pub fn fingerprint(&self) -> Result<String> {
        let mut seen = Seen { hashes: vec![hash::hex(&serde_json::to_vec(self)?)], files: 0, bytes: 0 };
        if self.root.is_empty() {
            let folder = Path::new(&self.cwd);
            for word in std::iter::once(&self.command).chain(&self.args).filter(|word| word.contains('/') || word.contains('.')) {
                let path = folder.join(word);
                if path.is_file() {
                    seen.file(&path)?;
                }
            }
        } else {
            seen.folder(Path::new(&self.root))?;
        }
        Ok(hash::hex(seen.hashes.join("\n").as_bytes()))
    }
}

struct Seen {
    hashes: Vec<String>,
    files: usize,
    bytes: u64,
}

impl Seen {
    fn file(&mut self, path: &Path) -> Result<()> {
        self.files += 1;
        self.bytes += path.metadata()?.len();
        if self.files > CODE_FILES || self.bytes > CODE_BYTES {
            return Err("This app has too much code for Crewdy to check".into());
        }
        self.hashes.push(format!("{} {}", path.display(), hash::hex(&std::fs::read(path)?)));
        Ok(())
    }

    fn folder(&mut self, folder: &Path) -> Result<()> {
        let mut entries = std::fs::read_dir(folder)?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let (kind, path) = (entry.file_type()?, entry.path());
            if kind.is_symlink() {
                // A link can go to code outside the app, which this check would not see.
                self.hashes.push(format!("{} -> {}", path.display(), path.read_link()?.display()));
                if path.is_file() {
                    self.file(&path)?;
                }
            } else if kind.is_file() {
                self.file(&path)?;
            } else if entry.file_name() != ".git" {
                self.folder(&path)?;
            }
        }
        Ok(())
    }
}

/// One app as the file holds it.
#[derive(Clone, Debug, Default)]
pub struct Entry {
    pub app: App,
    pub server: Server,
    /// Empty, `FROM_SOURCE`, or the key of an item in the person's own setup.
    pub origin: String,
    pub approved: String,
}

/// A short name for an app, with only what every agent takes in a tool name.
fn short_id(name: &str) -> String {
    let id: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let id = id.split('-').filter(|part| !part.is_empty()).collect::<Vec<_>>().join("-");
    let id: String = id.chars().take(ID_LIMIT).collect();
    if id.is_empty() { "app".into() } else { id.trim_end_matches('-').into() }
}

/// Adds an app, and returns its ID. `new` has the name, the description, the icon, the source, and the server.
pub fn add(db: &Db, new: &Entry) -> Result<String> {
    let name = new.app.name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > NAME_LIMIT {
        return Err(format!("Use 1 to {NAME_LIMIT} characters for the name").into());
    }
    let base = short_id(&name);
    let known: Vec<String> = list(db)?.into_iter().map(|entry| entry.app.id).collect();
    let id = std::iter::once(base.clone())
        .chain((2..).map(|count| format!("{base}-{count}")))
        .find(|id| !known.contains(id))
        .ok_or("no free name")?;
    db.conn().execute(
        "INSERT INTO apps (id, name, description, icon, source, origin, server, state) VALUES (?, ?, ?, ?, ?, ?, ?, '')",
        params![id, name, new.app.description, new.app.icon, new.app.source, new.origin, serde_json::to_string(&new.server)?],
    )?;
    Ok(id)
}

fn list_in(row: &Row, at: usize) -> rusqlite::Result<Vec<String>> {
    Ok(serde_json::from_str(&row.get::<_, String>(at)?).unwrap_or_default())
}

fn entry(row: &Row) -> rusqlite::Result<Entry> {
    let server: Server = serde_json::from_str(&row.get::<_, String>(6)?).unwrap_or_default();
    let id: String = row.get(0)?;
    let own = !server.is_local() || (server.root.is_empty() && server.cwd.is_empty());
    Ok(Entry {
        app: App {
            folder: if own { String::new() } else { server.folder(&id).display().to_string() },
            id,
            name: row.get(1)?,
            description: row.get(2)?,
            icon: row.get(3)?,
            source: row.get(4)?,
            local: server.is_local(),
            place: server.place(),
            state: row.get(8)?,
            problem: row.get(9)?,
            secrets: server.secrets.clone(),
            saved: list_in(row, 11)?,
            bots: list_in(row, 10)?,
            tools: Vec::new(),
        },
        origin: row.get(5)?,
        server,
        approved: row.get(7)?,
    })
}

/// Every app with its tools, by name.
pub fn list(db: &Db) -> Result<Vec<Entry>> {
    let conn = db.conn();
    let mut query = conn.prepare(
        "SELECT id, name, description, icon, source, origin, server, approved, state, problem, bots, saved FROM apps ORDER BY name, id",
    )?;
    let mut entries: Vec<Entry> = query.query_map([], entry)?.collect::<rusqlite::Result<_>>()?;
    let mut query = conn.prepare("SELECT app, name, description, class, says_read, off_for FROM app_tools ORDER BY name")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let app: String = row.get(0)?;
        if let Some(entry) = entries.iter_mut().find(|entry| entry.app.id == app) {
            entry.app.tools.push(AppTool {
                name: row.get(1)?,
                description: row.get(2)?,
                class: row.get(3)?,
                says_read: row.get(4)?,
                off_for: list_in(row, 5)?,
                always: calls::kind(&row.get::<_, String>(1)?).unwrap_or_default().into(),
            });
        }
    }
    Ok(entries)
}

pub fn get(db: &Db, id: &str) -> Result<Entry> {
    Ok(list(db)?.into_iter().find(|entry| entry.app.id == id).ok_or("Crewdy has no such app")?)
}

pub fn remove(db: &Db, id: &str) -> Result<()> {
    db.conn().execute("DELETE FROM apps WHERE id = ?", [id])?;
    Ok(())
}

pub fn set_state(db: &Db, id: &str, state: &str, problem: &str) -> Result<()> {
    db.conn().execute("UPDATE apps SET state = ?, problem = ? WHERE id = ?", params![state, redact(problem), id])?;
    Ok(())
}

pub fn set_approved(db: &Db, id: &str, fingerprint: &str) -> Result<()> {
    db.conn().execute("UPDATE apps SET approved = ? WHERE id = ?", [fingerprint, id])?;
    Ok(())
}

/// Saves the names of the secrets that an app needs, and of those that have a value.
pub fn set_secrets(db: &Db, entry: &Entry, saved: &[String]) -> Result<()> {
    db.conn().execute(
        "UPDATE apps SET server = ?, saved = ? WHERE id = ?",
        params![serde_json::to_string(&entry.server)?, serde_json::to_string(saved)?, entry.app.id],
    )?;
    Ok(())
}

pub fn set_bots(db: &Db, id: &str, bots: &[String]) -> Result<()> {
    db.conn().execute("UPDATE apps SET bots = ? WHERE id = ?", [&serde_json::to_string(bots)?, id])?;
    Ok(())
}

/// Adds or removes one name in a list.
pub fn switched(list: &[String], name: &str, on: bool) -> Vec<String> {
    let mut list: Vec<String> = list.iter().filter(|known| *known != name).cloned().collect();
    if on {
        list.push(name.into());
    }
    list
}

fn change_tool(db: &Db, app: &str, tool: &str, set: &str, value: &str) -> Result<()> {
    let changed = db.conn().execute(&format!("UPDATE app_tools SET {set} = ? WHERE app = ? AND name = ?"), [value, app, tool])?;
    if changed == 1 { Ok(()) } else { Err("This app has no such tool".into()) }
}

/// Lets a bot use a tool of an app, or not.
pub fn set_tool(db: &Db, app: &str, tool: &str, bot: &str, on: bool) -> Result<()> {
    let known = get(db, app)?.app.tools.into_iter().find(|known| known.name == tool).ok_or("This app has no such tool")?;
    change_tool(db, app, tool, "off_for", &serde_json::to_string(&switched(&known.off_for, bot, !on))?)
}

pub fn set_class(db: &Db, app: &str, tool: &str, class: &str) -> Result<()> {
    if ![READ, WRITE].contains(&class) {
        return Err("Use read or write".into());
    }
    change_tool(db, app, tool, "class", class)
}

pub fn delete_bot(db: &Db, bot: &str) -> Result<()> {
    for entry in list(db)?.iter().filter(|entry| entry.app.bots.iter().any(|id| id == bot)) {
        set_bots(db, &entry.app.id, &switched(&entry.app.bots, bot, false))?;
    }
    Ok(())
}

/// Saves the tools that an app has now. On the first list, each one asks the person. Later, a new one has no class, so no
/// bot sees it, and one that changed asks again.
pub fn save_tools(db: &Db, app: &str, tools: &[Tool]) -> Result<()> {
    let mut conn = db.conn();
    let all = conn.transaction()?;
    let first: bool = all.query_row("SELECT NOT EXISTS (SELECT 1 FROM app_tools WHERE app = ?)", [app], |row| row.get(0))?;
    let mut names = Vec::new();
    for tool in tools {
        let about: String = tool.description.chars().take(ABOUT_LIMIT).collect();
        let schema = tool.schema.to_string();
        let old: Option<(String, String, String)> = all
            .query_row("SELECT class, description, schema FROM app_tools WHERE app = ? AND name = ?", [app, &tool.name], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()?;
        let class = match &old {
            None => if first { WRITE } else { "" },
            Some((class, old_about, old_schema)) if class == READ && (*old_about != about || *old_schema != schema) => WRITE,
            Some((class, ..)) => class,
        };
        all.execute(
            "INSERT INTO app_tools (app, name, description, schema, class, says_read) VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT (app, name) DO UPDATE SET description = excluded.description, schema = excluded.schema,
             class = excluded.class, says_read = excluded.says_read",
            params![app, tool.name, about, schema, class, tool.reads],
        )?;
        names.push(tool.name.as_str());
    }
    all.execute(
        "DELETE FROM app_tools WHERE app = ? AND name NOT IN (SELECT value FROM json_each(?))",
        [app, &serde_json::to_string(&names)?],
    )?;
    Ok(all.commit()?)
}

/// A tool of an app that a bot can use.
#[derive(Clone, Debug)]
pub struct Usable {
    /// The name that the agent sees, such as "linear__list_issues".
    pub name: String,
    pub app: App,
    pub tool: AppTool,
    pub schema: Value,
}

/// The name of an app's tool for the agents. A name that is too long gets a part of its hash.
fn agent_name(app: &str, tool: &str) -> String {
    let safe: String = tool.chars().map(|c| if c.is_ascii_alphanumeric() || "_-".contains(c) { c } else { '_' }).collect();
    let name = format!("{app}__{safe}");
    if name.len() <= TOOL_LIMIT && safe == tool {
        return name;
    }
    let name: String = name.chars().take(TOOL_LIMIT - HASH_LENGTH - 1).collect();
    format!("{name}_{}", &hash::hex(tool.as_bytes())[..HASH_LENGTH])
}

/// True for a name that `agent_name` makes.
pub fn is_app_tool(name: &str) -> bool {
    name.contains("__")
}

/// Every tool that a bot can use now.
pub fn usable(db: &Db, bot: &str) -> Result<Vec<Usable>> {
    let from_setup = settings::load().setup_servers;
    let on = |entry: &Entry| {
        let theirs = !entry.origin.is_empty() && entry.origin != FROM_SOURCE;
        entry.app.state == "connected" && (from_setup || !theirs) && entry.app.bots.iter().any(|id| id == bot)
    };
    let mut found: Vec<Usable> = Vec::new();
    for entry in list(db)?.into_iter().filter(on) {
        for tool in &entry.app.tools {
            let name = agent_name(&entry.app.id, &tool.name);
            if tool.class.is_empty() || tool.off_for.iter().any(|id| id == bot) || found.iter().any(|known| known.name == name) {
                continue;
            }
            let schema: String = db.conn().query_row(
                "SELECT schema FROM app_tools WHERE app = ? AND name = ?",
                [&entry.app.id, &tool.name],
                |row| row.get(0),
            )?;
            found.push(Usable { name, app: entry.app.clone(), tool: tool.clone(), schema: serde_json::from_str(&schema)? });
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tool(name: &str, about: &str) -> Tool {
        Tool { name: name.into(), description: about.into(), schema: json!({"type": "object"}), reads: true }
    }

    fn new(name: &str, url: &str) -> Entry {
        let server = Server { url: url.into(), ..Server::default() };
        Entry { app: App { name: name.into(), ..App::default() }, server, ..Entry::default() }
    }

    fn classes(db: &Db, id: &str) -> Vec<(String, String)> {
        get(db, id).unwrap().app.tools.into_iter().map(|tool| (tool.name, tool.class)).collect()
    }

    #[test]
    fn a_new_tool_stays_hidden_and_a_changed_one_asks_again() {
        let db = Db::in_memory();
        let id = add(&db, &new("My Notes!", "https://a.example/mcp")).unwrap();
        assert_eq!((id.as_str(), add(&db, &new("my notes", "x")).unwrap().as_str()), ("my-notes", "my-notes-2"));
        save_tools(&db, &id, &[tool("find", "Finds"), tool("list", "Lists")]).unwrap();
        assert!(classes(&db, &id).iter().all(|(_, class)| class == WRITE));
        set_class(&db, &id, "find", READ).unwrap();
        set_class(&db, &id, "list", READ).unwrap();
        assert!(set_class(&db, &id, "find", "").is_err() && set_class(&db, &id, "nope", READ).is_err());
        save_tools(&db, &id, &[tool("find", "Finds"), tool("list", "Lists and sends"), tool("wipe", "")]).unwrap();
        let wanted = [("find", READ), ("list", WRITE), ("wipe", "")].map(|(name, class)| (name.into(), class.into()));
        assert_eq!(classes(&db, &id), wanted);
        set_state(&db, &id, "connected", "").unwrap();
        assert!(usable(&db, "b1").unwrap().is_empty());
        set_bots(&db, &id, &["b1".into()]).unwrap();
        set_tool(&db, &id, "list", "b1", false).unwrap();
        let names = |bot: &str| usable(&db, bot).unwrap().into_iter().map(|tool| tool.name).collect::<Vec<_>>();
        assert_eq!((names("b1"), names("b2").len()), (vec!["my-notes__find".to_string()], 0));
        save_tools(&db, &id, &[tool("list", "Lists")]).unwrap();
        assert_eq!(classes(&db, &id).len(), 1);
        delete_bot(&db, "b1").unwrap();
        assert!(get(&db, &id).unwrap().app.bots.is_empty());
        remove(&db, &id).unwrap();
        assert!(get(&db, &id).is_err());
    }

    #[test]
    fn every_agent_takes_the_name_of_a_tool() {
        assert_eq!(agent_name("linear", "list_issues"), "linear__list_issues");
        let (one, two) = (agent_name("a", &"x".repeat(80)), agent_name("a", &"x".repeat(81)));
        assert!(one.len() == TOOL_LIMIT && one != two);
        assert_ne!(agent_name("a", "get.item"), agent_name("a", "get/item"));
        assert!(agent_name("a", "get.item").chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c)));
        assert_eq!((short_id("GitHub (work)").as_str(), short_id("日本").as_str()), ("github-work", "app"));
    }

    #[test]
    fn changed_code_or_a_changed_command_has_another_fingerprint() {
        let root = std::env::temp_dir().join(format!("crewdy-app-{}", std::process::id()));
        std::fs::create_dir_all(root.join("lib/.git")).unwrap();
        std::fs::write(root.join("lib/a.js"), "one").unwrap();
        let app = Server { command: "node".into(), args: vec!["lib/a.js".into()], root: root.display().to_string(), ..Server::default() };
        let mine = Server { root: String::new(), cwd: root.display().to_string(), ..app.clone() };
        let (first, second) = (app.fingerprint().unwrap(), mine.fingerprint().unwrap());
        std::fs::write(root.join("lib/.git/x"), "x").unwrap();
        assert_eq!((app.fingerprint().unwrap(), mine.fingerprint().unwrap()), (first.clone(), second.clone()));
        std::fs::write(root.join("lib/a.js"), "two").unwrap();
        assert!(app.fingerprint().unwrap() != first && mine.fingerprint().unwrap() != second);
        let other = Server { args: vec!["lib/a.js".into(), "--all".into()], ..app.clone() };
        assert_ne!(other.fingerprint().unwrap(), app.fingerprint().unwrap());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_command_shows_all_that_runs() {
        let args = ["-y", "a pkg", ""].map(String::from).to_vec();
        let env = [("MODE".to_string(), "x;y".to_string())].into();
        assert_eq!(Server { command: "npx".into(), args, env, ..Server::default() }.place(), "MODE='x;y' npx -y 'a pkg' ''");
    }
}
