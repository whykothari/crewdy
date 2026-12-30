//! What the person already set up in Claude Code and Codex: skills, memory files, and MCP servers. Crewdy only reads
//! these files. A bot gets an item only when its switch in Settings is on and the person picked the bot.

use crate::api::Crewdy;
use crate::apps::{self, Entry};
use crate::catalog::read_server;
use crate::connect::CONNECTED;
use crate::db::Db;
use crate::harness::testing;
use crate::redact::redact;
use crate::state::State;
use crate::{Result, data_dir, settings, skills, state_path};
use crewdy_protocol::{App, SetupItem, Skill};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

const SKILL: &str = "skill";
const MEMORY: &str = "memory";
const SERVER: &str = "server";
const CLAUDE: &str = "Claude Code";
const CODEX: &str = "Codex";
const SKILL_FOLDERS: [(&str, &str); 3] = [(".claude/skills", CLAUDE), (".codex/skills", CODEX), (".agents/skills", "Shared")];
const MEMORY_FILES: [(&str, &str); 2] = [(".claude/CLAUDE.md", CLAUDE), (".codex/AGENTS.md", CODEX)];
const FILE_LIMIT: u64 = 2_000_000;
const MEMORY_LIMIT: usize = 20_000;
/// A memory file can name other files, which can name others again.
const IMPORT_DEPTH: usize = 3;

/// The home folder. Tests read a folder of their own, never the real setup of the person.
fn home() -> PathBuf {
    if testing() { data_dir().join("home") } else { std::env::home_dir().unwrap_or_default() }
}

fn read(path: &Path) -> Option<String> {
    path.metadata().ok().filter(|file| file.is_file() && file.len() <= FILE_LIMIT)?;
    std::fs::read_to_string(path).ok()
}

/// The text after the spaces, the line breaks, and the comments at its start.
fn skip_blank(mut text: &str) -> &str {
    loop {
        text = text.trim_start();
        if !text.starts_with('#') {
            return text;
        }
        text = text.split_once('\n').map_or("", |(_, more)| more);
    }
}

/// A value of a TOML file, as far as the MCP part of the Codex config needs it: a text, a list, or a small table.
/// Returns the value and the rest of the text.
fn toml_value(text: &str) -> Option<(Value, &str)> {
    let text = text.trim_start();
    match text.chars().next()? {
        '"' => {
            let mut end = 1;
            while !text[end..].starts_with('"') {
                end += if text[end..].starts_with('\\') { 1 + text[end + 1..].chars().next()?.len_utf8() } else { text[end..].chars().next()?.len_utf8() };
            }
            // The escapes that both formats know are the same.
            Some((serde_json::from_str(&text[..=end]).ok()?, &text[end + 1..]))
        }
        '\'' => {
            let (value, rest) = text[1..].split_once('\'')?;
            Some((value.into(), rest))
        }
        '[' => {
            let (mut list, mut rest) = (Vec::new(), skip_blank(&text[1..]));
            while !rest.starts_with(']') {
                let (value, more) = toml_value(rest)?;
                list.push(value);
                rest = after_comma(more);
            }
            Some((list.into(), &rest[1..]))
        }
        '{' => {
            let (mut table, mut rest) = (Map::new(), skip_blank(&text[1..]));
            while !rest.starts_with('}') {
                let (name, more) = rest.split_once('=')?;
                let (value, more) = toml_value(more)?;
                table.insert(name.trim().trim_matches('"').into(), value);
                rest = after_comma(more);
            }
            Some((table.into(), &rest[1..]))
        }
        _ => {
            let end = text.find([',', ']', '}', '\n', '#']).unwrap_or(text.len());
            let word = Some(text[..end].trim()).filter(|word| !word.is_empty())?;
            Some((serde_json::from_str(word).unwrap_or_else(|_| word.into()), &text[end..]))
        }
    }
}

/// The next value of a list or a table.
fn after_comma(text: &str) -> &str {
    let text = skip_blank(text);
    skip_blank(text.strip_prefix(',').unwrap_or(text))
}

/// The `[mcp_servers.<name>]` tables of a Codex config.
fn codex_servers(text: &str) -> Map<String, Value> {
    let (mut servers, mut table) = (Map::new(), None::<(String, Option<String>)>);
    let mut rest = text;
    while !rest.is_empty() {
        let (line, more) = rest.split_once('\n').unwrap_or((rest, ""));
        let clean = line.trim();
        if let Some(head) = clean.strip_prefix('[') {
            let head = head.split(']').next().unwrap_or_default();
            table = head.strip_prefix("mcp_servers.").map(|name| match name.rsplit_once('.') {
                Some((server, part)) if !name.ends_with('"') => (server.trim_matches('"').into(), Some(part.into())),
                _ => (name.trim_matches('"').into(), None),
            });
        } else if let (Some((server, part)), Some((name, value))) = (&table, clean.split_once('='))
            && !clean.starts_with('#')
            && !value.is_empty()
        {
            let name = name.trim().trim_matches('"').to_string();
            // A list can go over more lines, so the value reads from the whole rest.
            let from = &rest[rest.find('=').map_or(0, |at| at + 1)..];
            if let Some((value, after)) = toml_value(from) {
                let place = servers.entry(server.clone()).or_insert_with(|| Map::new().into());
                let place = if let Some(part) = part { &mut place[part.as_str()] } else { place };
                if place.is_null() {
                    *place = Map::new().into();
                }
                if let Some(place) = place.as_object_mut() {
                    place.insert(name, value);
                }
                rest = after.split_once('\n').map_or("", |(_, more)| more);
                continue;
            }
        }
        rest = more;
    }
    servers
}

/// The servers of both agents: the key, the agent, the file, the name, and the entry.
fn servers(home: &Path) -> Vec<(String, &'static str, PathBuf, String, Value)> {
    let (claude, codex) = (home.join(".claude.json"), home.join(".codex/config.toml"));
    let of_claude = read(&claude).and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let of_claude = of_claude.and_then(|config| config["mcpServers"].as_object().cloned()).unwrap_or_default();
    let mut of_codex = codex_servers(&read(&codex).unwrap_or_default());
    for entry in of_codex.values_mut() {
        // Codex has other names for the headers. The values are secrets, so only the names count.
        let mut headers = entry["http_headers"].as_object().cloned().unwrap_or_default();
        headers.extend(entry["env_http_headers"].as_object().cloned().unwrap_or_default());
        if entry["bearer_token_env_var"].is_string() {
            headers.insert("Authorization".into(), "".into());
        }
        entry["headers"] = headers.into();
    }
    let all = [(CLAUDE, claude, of_claude), (CODEX, codex, of_codex)];
    all.into_iter()
        .flat_map(|(agent, path, servers)| {
            servers.into_iter().map(move |(name, entry)| (format!("{SERVER}:{agent}:{name}"), agent, path.clone(), name, entry))
        })
        .collect()
}

/// Reads one server with no value of a secret in it.
fn server(entry: &Value) -> Result<apps::Server> {
    let server = read_server(entry, true)?;
    let place = server.place();
    if redact(&place) != place || server.url.contains('?') || server.holds_key() {
        return Err("Its command or address has a key in it. Add this app yourself, and type the key in its own field.".into());
    }
    Ok(server)
}

fn bots_of(db: &Db, key: &str) -> Vec<String> {
    let bots = db.conn().query_row("SELECT bots FROM setup WHERE key = ?", [key], |row| row.get::<_, String>(0));
    bots.ok().and_then(|bots| serde_json::from_str(&bots).ok()).unwrap_or_default()
}

/// Every item of the kinds that are on in Settings.
fn scan(db: &Db, home: &Path) -> Result<Vec<SetupItem>> {
    let settings = settings::load();
    let (mut items, mut seen) = (Vec::new(), Vec::new());
    let mut add = |kind: &str, agent: &str, name: String, path: &Path| {
        // The folder of one agent is often a link to the folder of another.
        let real = path.canonicalize().unwrap_or_else(|_| path.into());
        if !seen.contains(&real) {
            seen.push(real);
            let key = format!("{kind}:{}", path.display());
            let bots = bots_of(db, &key);
            items.push(SetupItem { key, kind: kind.into(), name, agent: agent.into(), path: path.display().to_string(), bots, ..SetupItem::default() });
        }
    };
    if settings.setup_skills {
        for (folder, agent) in SKILL_FOLDERS {
            for skill in skills::in_folder(&home.join(folder)) {
                add(SKILL, agent, skill.name, Path::new(&skill.source));
            }
        }
    }
    if settings.setup_memory {
        for (file, agent) in MEMORY_FILES {
            let path = home.join(file);
            if path.is_file() {
                add(MEMORY, agent, file.rsplit('/').next().unwrap_or(file).into(), &path);
            }
        }
    }
    if settings.setup_servers {
        let connected = apps::list(db)?;
        for (key, agent, path, name, entry) in servers(home) {
            let app = connected.iter().find(|entry| entry.origin == key).map(|entry| entry.app.clone()).unwrap_or_default();
            let (place, problem) = server(&entry).map_or_else(|error| (String::new(), error.to_string()), |server| (server.place(), String::new()));
            items.push(SetupItem { key, kind: SERVER.into(), name, agent: agent.into(), path: path.display().to_string(), place, app: app.id, bots: app.bots, problem });
        }
    }
    Ok(items)
}

/// The text of a memory file, with the files that it imports in a line such as `@~/notes.md`.
fn memory_text(path: &Path, home: &Path, depth: usize) -> String {
    let folder = path.parent().unwrap_or(home);
    let lines = read(path).unwrap_or_default();
    let line = |line: &str| {
        let named = line.trim().strip_prefix('@').filter(|name| name.ends_with(".md") && !name.contains(char::is_whitespace));
        let Some(name) = named.filter(|_| depth > 0) else {
            return line.to_string();
        };
        let path = name.strip_prefix("~/").map_or_else(|| folder.join(name), |rest| home.join(rest));
        // Only files of the person's home, and never a hidden store of keys.
        let known = path.canonicalize().is_ok_and(|path| home.canonicalize().is_ok_and(|home| path.starts_with(home)));
        if known { memory_text(&path, home, depth - 1) } else { String::new() }
    };
    lines.lines().map(line).collect::<Vec<_>>().join("\n").trim().chars().take(MEMORY_LIMIT).collect()
}

/// What the person's memory files say, for one bot, or an empty text.
pub fn memory_for(db: &Db, bot: &str) -> Result<String> {
    if !settings::load().setup_memory {
        return Ok(String::new());
    }
    let home = home();
    let items = scan(db, &home)?;
    let mine = items.iter().filter(|item| item.kind == MEMORY && item.bots.iter().any(|id| id == bot));
    Ok(mine.map(|item| format!("From {}:\n{}", item.name, redact(&memory_text(Path::new(&item.path), &home, IMPORT_DEPTH)))).collect::<Vec<_>>().join("\n\n"))
}

/// True for an app whose skills a bot can get. Before the person approved the app, its text must not reach a bot.
fn brings_skills(entry: &Entry) -> bool {
    !entry.server.root.is_empty() && !entry.app.bots.is_empty() && entry.app.state == CONNECTED
}

/// Every skill: Crewdy's own first, then those of the person's setup and of the connected apps.
pub fn all_skills(db: &Db) -> Result<Vec<Skill>> {
    let mut all = skills::list(db)?;
    let mut found = Vec::new();
    for item in scan(db, &home())?.into_iter().filter(|item| item.kind == SKILL && !item.bots.is_empty()) {
        found.extend(skills::in_file(Path::new(&item.path)).map(|skill| Skill { bots: item.bots, source: item.agent, on: true, ..skill }));
    }
    for entry in apps::list(db)?.into_iter().filter(brings_skills) {
        let from_app = skills::of_app(Path::new(&entry.server.root)).into_iter();
        found.extend(from_app.map(|skill| Skill { bots: entry.app.bots.clone(), source: entry.app.name.clone(), on: true, from_app: true, ..skill }));
    }
    for skill in found {
        if all.iter().all(|known| known.name != skill.name) {
            all.push(skill);
        }
    }
    Ok(all)
}

impl Crewdy {
    /// The skills for a prompt. When the prompt runs a skill of an app, the code of the app must still be the approved
    /// code. This check reads all of the code, so no other prompt waits for it.
    pub(crate) fn skills_for(&self, text: &str) -> Result<Vec<Skill>> {
        let skills = all_skills(&self.db)?;
        let Some((skill, _)) = skills::called(&skills, text).filter(|(skill, _)| skill.from_app) else {
            return Ok(skills);
        };
        for entry in apps::list(&self.db)?.iter().filter(|entry| entry.app.name == skill.source && brings_skills(entry)) {
            if let Some((state, problem)) = self.blocked(entry)? {
                apps::set_state(&self.db, &entry.app.id, state, &problem)?;
                self.changed();
                return Err(format!("{} waits for you in Settings, Apps", entry.app.name).into());
            }
        }
        Ok(skills)
    }

    pub(crate) fn scan_setup(&self) -> Result<Vec<SetupItem>> {
        scan(&self.db, &home())
    }

    /// Picks the bots that can use an item. A server becomes an app, so its tools ask as those of any app.
    pub(crate) fn set_setup(&self, key: &str, bots: &[String]) -> Result<()> {
        let state = State::load(&state_path())?;
        if bots.iter().any(|bot| state.bot(bot).is_none()) {
            return Err("This bot is not in your crew".into());
        }
        let item = self.scan_setup()?.into_iter().find(|item| item.key == key).ok_or("Crewdy does not find this any more")?;
        if !item.problem.is_empty() {
            return Err(item.problem.into());
        }
        if item.kind != SERVER {
            self.db.conn().execute("INSERT OR REPLACE INTO setup (key, bots) VALUES (?, ?)", [key, &serde_json::to_string(bots)?])?;
            self.changed();
            return Ok(());
        }
        let known = apps::list(&self.db)?.into_iter().find(|entry| entry.origin == key);
        let id = match known {
            Some(entry) => entry.app.id,
            None if bots.is_empty() => return Ok(()),
            None => {
                let (.., name, entry) = servers(&home()).into_iter().find(|(known, ..)| known == key).ok_or("Crewdy does not find this any more")?;
                let app = App { name, source: item.agent, ..App::default() };
                let id = apps::add(&self.db, &Entry { app, server: server(&entry)?, origin: key.into(), ..Entry::default() })?;
                apps::set_bots(&self.db, &id, bots)?;
                self.connect(&id)?.id
            }
        };
        apps::set_bots(&self.db, &id, bots)?;
        self.changed();
        Ok(())
    }

    /// A deleted bot leaves every item.
    pub(crate) fn leave_setup(&self, bot: &str) -> Result<()> {
        apps::delete_bot(&self.db, bot)?;
        let conn = self.db.conn();
        conn.execute(
            "UPDATE setup SET bots = (SELECT json_group_array(value) FROM json_each(setup.bots) WHERE value <> ?1)",
            [bot],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_codex_config_gives_its_servers() {
        let config = r#"
model = "x"
[mcp_servers.docs]
command = "npx"   # the program
args = [
  "-y", 'a # b',
  "c\"d",
]
enabled = true
[mcp_servers.docs.env]
"API_KEY" = "sk-1"
[mcp_servers."my web"]
url = "https://a.example/mcp"
bearer_token_env_var = "T"
http_headers = { "X-A" = "1", B = "2" }
[other]
command = "no"
"#;
        let servers = codex_servers(config);
        assert_eq!(servers["docs"], json!({"command": "npx", "args": ["-y", "a # b", "c\"d"], "enabled": true, "env": {"API_KEY": "sk-1"}}));
        assert_eq!(servers["my web"]["http_headers"], json!({"X-A": "1", "B": "2"}));
        assert_eq!(servers.len(), 2);
        assert!(codex_servers("[mcp_servers.x]\nargs = [\"a\n").is_empty());
    }

    #[test]
    fn a_comment_or_a_stray_sign_does_not_stop_the_codex_config() {
        let config = "[mcp_servers.a]\nargs = [ # all\n  \"-y\", # yes\n  # none\n  \"b\" # last\n]\nenv = { A = \"1\", # one\n B = 2 }\n";
        assert_eq!(codex_servers(config)["a"], json!({"args": ["-y", "b"], "env": {"A": "1", "B": 2}}));
        for broken in ["[1, }", "[,", "{ a = }", "{ a = 1, ]", "{ a = ] }", "[ # x", "", "# x"] {
            assert_eq!(toml_value(broken), None, "{broken}");
            let config = format!("[mcp_servers.a]\nargs = {broken}\ncommand = \"x\"\n");
            assert!(codex_servers(&config).get("a").is_none_or(|a| a["args"].is_null()), "{broken}");
        }
    }

    #[test]
    fn no_secret_leaves_the_setup() {
        let local = server(&json!({"command": "npx", "args": ["x"], "env": {"API_KEY": "sk-1", "MODE": "fast"}})).unwrap();
        assert_eq!((local.secrets.len(), local.env.len()), (2, 0));
        for held in [
            json!({"command": "npx", "args": ["--api-key", "sk-1234567890abcdefghij"]}),
            json!({"url": "https://a.example/mcp?key=abc"}),
            json!({"url": "https://a.example/s/550e8400-e29b-41d4-a716-446655440000/mcp"}),
            json!({"command": "npx", "args": ["x", "9f8a7b6c5d4e3f2a1b0c9f8a7b6c5d4e"]}),
        ] {
            assert!(server(&held).unwrap_err().to_string().contains("has a key"), "{held}");
        }
    }

    #[test]
    fn a_memory_file_brings_the_files_that_it_names() {
        let home = std::env::temp_dir().join(format!("crewdy-setup-{}", std::process::id()));
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(home.join(".claude/CLAUDE.md"), "@~/rules.md\n@/etc/hosts.md\nBe kind @home.md now").unwrap();
        std::fs::write(home.join("rules.md"), "Use tea\n@rules.md").unwrap();
        let text = memory_text(&home.join(".claude/CLAUDE.md"), &home, 1);
        assert_eq!(text, "Use tea\n@rules.md\n\nBe kind @home.md now");
        std::fs::remove_dir_all(home).unwrap();
    }
}
