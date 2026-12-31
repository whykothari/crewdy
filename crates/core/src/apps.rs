//! The apps that the person connected, and their tools. Crewdy decides what a tool may do, not the app: a tool of a new
//! app asks the person at each call, and a tool that an app adds later stays hidden until the person looks at it.

use crate::db::Db;
use crate::hash;
use crate::mcp::Tool;
use crate::redact::{looks_like_key, redact};
use crate::{Result, calls, data_dir, settings};
use crewdy_protocol::{App, AppTool};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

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
const CODE_FILES: usize = 100_000;
const CODE_BYTES: u64 = 1_000_000_000;
/// What stands between the paths in one word of a command, such as `--require=./a.js`.
const BETWEEN: [char; 14] = ['=', ' ', '\t', '\n', '"', '\'', ';', ',', '|', '&', '(', ')', '<', '>'];
/// The ends of the names of environment variables that hold a secret.
const KEY_NAMES: [&str; 8] = ["KEY", "TOKEN", "SECRET", "PASSWORD", "PASSWD", "PASS", "AUTH", "CREDENTIALS"];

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

    /// A word of the command with the folders of the app in it.
    pub fn filled(&self, text: &str, app: &str) -> String {
        text.replace("${PLUGIN_ROOT}", &self.root).replace("${PLUGIN_DATA}", &self.data(app).display().to_string())
    }

    /// True when the address, a word of the command, or a value has a key in it. The place of an app is no secret store.
    pub fn holds_key(&self) -> bool {
        let page = self.url.split_once("://").map_or("", |(_, rest)| rest).split_once(['/', '?', '#']);
        // A path on this computer can have such a part, for example a temp folder.
        let is_path = |word: &str| word.starts_with(['/', '.', '~']);
        page.is_some_and(|(_, page)| looks_like_key(page))
            || self.args.iter().flat_map(|arg| arg.split('=')).any(|word| !is_path(word) && looks_like_key(word))
            || self.env.iter().any(|(name, value)| {
                let name = name.to_uppercase();
                !value.is_empty() && KEY_NAMES.iter().any(|end| name.ends_with(end)) || !is_path(value) && looks_like_key(value)
            })
    }

    /// Refuses an app from a source whose command names a file outside the app, because its fingerprint does not see that
    /// file. The data folder of the app is fine for anything but the command.
    pub fn stays_inside(&self, app: &str) -> Result<()> {
        if self.root.is_empty() {
            return Ok(());
        }
        let (root, data, folder) = (Path::new(&self.root), self.data(app), self.folder(app));
        let known = |path: &str, with_data: bool| {
            let path = folder.join(self.filled(path, app));
            is_seen(root, &path) || (with_data && real(&path).starts_with(real(&data)))
        };
        let named = |word: &String| {
            // An address on the web is no path. The text before it can be one.
            let word = if word.contains("file:") { word } else { word.split("://").next().unwrap_or_default() };
            let mut parts = word.split(BETWEEN).flat_map(|part| part.split(':')).filter(|part| part.contains('/') || *part == "..");
            parts.any(|part| part.starts_with('~') || !known(part, true))
        };
        let command = &self.command;
        if !is_seen(root, &folder) || (command.contains('/') && !known(command, false)) || self.args.iter().chain(self.env.values()).any(named) {
            return Err("Its command uses a file outside the app, which Crewdy cannot check".into());
        }
        Ok(())
    }

    /// A hash of the command and of the code that Crewdy can see. When it changes, the person must approve it again.
    /// `commit` is that of the git source, because an app can load code from another folder of its source.
    pub fn fingerprint(&self, app: &str, commit: &str) -> Result<String> {
        self.stays_inside(app)?;
        let hashes = vec![hash::hex(&serde_json::to_vec(self)?), commit.into()];
        let mut seen = Seen { hashes, files: 0, bytes: 0, root: PathBuf::from(&self.root) };
        if self.root.is_empty() {
            let folder = self.folder(app);
            for word in std::iter::once(&self.command).chain(&self.args).filter(|word| word.contains('/') || word.contains('.')) {
                let path = folder.join(self.filled(word, app));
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

/// The path with no link and no `..` in it, also for a file that is not there.
fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| {
        let mut above = path.parent().map(real).unwrap_or_default();
        match path.components().next_back() {
            Some(Component::ParentDir) => drop(above.pop()),
            Some(part) => above.push(part),
            None => {}
        }
        above
    })
}

/// True for a place in an app that its fingerprint covers. The history of git is not in it.
fn is_seen(root: &Path, path: &Path) -> bool {
    real(path).strip_prefix(real(root)).is_ok_and(|inner| inner.iter().all(|part| part != ".git"))
}

struct Seen {
    root: PathBuf,
    hashes: Vec<String>,
    files: usize,
    bytes: u64,
}

impl Seen {
    fn file(&mut self, path: &Path) -> Result<()> {
        self.files += 1;
        self.bytes += path.metadata()?.len();
        if self.files > CODE_FILES || self.bytes > CODE_BYTES {
            return Err("This app has more than 100,000 files or 1 GB of code, which is too much for Crewdy to check at each start".into());
        }
        self.hashes.push(format!("{} {}", path.display(), hash::hex_of(std::fs::File::open(path)?)?));
        Ok(())
    }

    fn folder(&mut self, folder: &Path) -> Result<()> {
        let mut entries = std::fs::read_dir(folder)?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let (kind, path) = (entry.file_type()?, entry.path());
            if kind.is_symlink() {
                self.hashes.push(format!("{} -> {}", path.display(), path.read_link()?.display()));
                if path.is_file() {
                    self.file(&path)?;
                } else if path.is_dir() && !is_seen(&self.root, &path) {
                    // The walk sees a folder of the app at its own place, but nothing outside the app.
                    return Err(format!("This app has a link to a folder that Crewdy cannot check: {}", path.display()).into());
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
        // Crewdy keeps its own secrets under names with a colon.
        assert_eq!(short_id("crewdy:phone"), "crewdy-phone");
    }

    #[test]
    fn changed_code_or_a_changed_command_has_another_fingerprint() {
        let root = std::env::temp_dir().join(format!("crewdy-app-{}", std::process::id()));
        std::fs::create_dir_all(root.join("lib/.git")).unwrap();
        std::fs::write(root.join("lib/a.js"), "one").unwrap();
        let app = Server { command: "node".into(), args: vec!["lib/a.js".into()], root: root.display().to_string(), ..Server::default() };
        let mine = Server { root: String::new(), cwd: root.display().to_string(), ..app.clone() };
        let print = |server: &Server| server.fingerprint("x", "c1").unwrap();
        let (first, second) = (print(&app), print(&mine));
        std::fs::write(root.join("lib/.git/x"), "x").unwrap();
        assert_eq!((print(&app), print(&mine)), (first.clone(), second.clone()));
        assert_ne!(app.fingerprint("x", "c2").unwrap(), first);
        std::fs::write(root.join("lib/a.js"), "two").unwrap();
        assert!(print(&app) != first && print(&mine) != second);
        let other = Server { args: vec!["lib/a.js".into(), "--all".into()], ..app.clone() };
        assert_ne!(print(&other), print(&app));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn code_outside_an_app_from_a_source_is_refused() {
        use std::os::unix::fs::symlink;
        let base = std::env::temp_dir().join(format!("crewdy-out-{}", std::process::id()));
        let root = base.join("app");
        for folder in [root.join("lib"), root.join(".git"), base.join("other")] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let app = |command: &str, args: &[&str]| Server {
            command: command.into(),
            args: args.iter().map(ToString::to_string).collect(),
            root: root.display().to_string(),
            ..Server::default()
        };
        for (command, args) in [
            ("node", vec!["${PLUGIN_ROOT}/lib/a.js", "lib/../b.js", "--db=${PLUGIN_DATA}/x.db", "@scope/pkg", "https://a.example/x?y=/z"]),
            ("./lib/run", vec!["-y"]),
        ] {
            app(command, &args).stays_inside("x").unwrap();
        }
        for (command, args) in [
            ("../../x", vec![]),
            ("/bin/sh", vec![]),
            ("${PLUGIN_DATA}/x", vec![]),
            ("node", vec!["${PLUGIN_ROOT}/../../x"]),
            ("node", vec!["--import=file:///x.js"]),
            ("node", vec!["--require=../other/x.js"]),
            ("node", vec![".git/x.js"]),
            ("sh", vec!["-c", "cd .. && node x"]),
            ("node", vec!["~/x.js"]),
        ] {
            assert!(app(command, &args).stays_inside("x").is_err(), "{command} {args:?}");
        }
        assert!(Server { env: [("NODE_PATH".into(), "../other".into())].into(), ..app("node", &[]) }.stays_inside("x").is_err());
        symlink(root.join("lib"), root.join("again")).unwrap();
        app("node", &[]).fingerprint("x", "").unwrap();
        symlink(base.join("other"), root.join("out")).unwrap();
        assert!(app("node", &[]).fingerprint("x", "").unwrap_err().to_string().contains("link to a folder"));
        assert!(app("node", &["out/x.js"]).stays_inside("x").is_err());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_key_in_a_place_is_found() {
        let web = |url: &str| Server { url: url.into(), ..Server::default() };
        let local = |arg: &str| Server { command: "npx".into(), args: vec![arg.into()], ..Server::default() };
        let named = |name: &str, value: &str| Server { env: [(name.to_string(), value.to_string())].into(), ..Server::default() };
        assert!(web("https://a.example/s/550e8400-e29b-41d4-a716-446655440000/mcp").holds_key());
        assert!(!web("https://my-app-9f8a7b6c5d4e3f2a1b0c.a.example/v1/mcp-server").holds_key());
        assert!(local("--code=9f8a7b6c5d4e3f2a1b0c").holds_key());
        assert!(!local("/tmp/9f8a7b6c5d4e3f2a1b0c/x.js").holds_key() && !local("@scope/mcp-server-2@1.2.3-beta4").holds_key());
        assert!(named("NOTES_KEY", "abc").holds_key() && !named("MODE", "fast").holds_key() && !named("API_KEY", "").holds_key());
    }

    #[test]
    fn a_command_shows_all_that_runs() {
        let args = ["-y", "a pkg", ""].map(String::from).to_vec();
        let env = [("MODE".to_string(), "x;y".to_string())].into();
        assert_eq!(Server { command: "npx".into(), args, env, ..Server::default() }.place(), "MODE='x;y' npx -y 'a pkg' ''");
    }
}
