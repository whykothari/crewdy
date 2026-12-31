//! Skills: instructions that the person saves once and runs by name, as "/weekly-report" or "run weekly report". Each
//! one is a file, skills/<name>/SKILL.md, so the person can edit it in any editor. A skill that is new on disk, or that
//! changed there, stays off until the person turns it on.

use crate::catalog::inside;
use crate::db::Db;
use crate::{Result, data_dir, only_mine};
use crewdy_protocol::Skill;
use rusqlite::{OptionalExtension, params};
use std::path::{Path, PathBuf};

const NAME_LENGTH: std::ops::RangeInclusive<usize> = 2..=40;
const TEXT_LIMIT: usize = 20_000;
const FENCE: &str = "---";

fn folder() -> PathBuf {
    data_dir().join("skills")
}

/// A name is also a folder name, so it has only letters, digits, and hyphens.
fn check_name(name: &str) -> Result<()> {
    let good = NAME_LENGTH.contains(&name.len())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.starts_with('-');
    if good { Ok(()) } else { Err("Use 2 to 40 lowercase letters, digits, and hyphens for the name".into()) }
}

/// The description from the header of the file, and the text after the header.
fn parse(file: &str) -> (String, String) {
    let Some((header, body)) = file.strip_prefix(FENCE).and_then(|rest| rest.split_once("\n---")) else {
        return (String::new(), file.trim().into());
    };
    let about = header.lines().find_map(|line| line.strip_prefix("description:")).unwrap_or_default();
    (about.trim().trim_matches('"').into(), body.trim().into())
}

fn read(db: &Db, name: &str) -> Result<Skill> {
    let file = std::fs::read_to_string(folder().join(name).join("SKILL.md"))?;
    let (description, instructions) = parse(&file);
    let row: Option<(bool, String)> = db
        .conn()
        .query_row("SELECT is_on AND file = ?2, bots FROM skills WHERE name = ?1", [name, &file], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let (on, bots) = row.unwrap_or_default();
    Ok(Skill { name: name.into(), description, instructions, bots: serde_json::from_str(&bots).unwrap_or_default(), on, ..Skill::default() })
}

/// A skill of an app or of another agent. It can use other files in its folder, so the bot gets the place.
pub fn in_file(path: &Path) -> Option<Skill> {
    let place = path.parent()?;
    let name = place.file_name()?.to_str()?.to_lowercase();
    check_name(&name).ok()?;
    let (description, text) = parse(&std::fs::read_to_string(path).ok().filter(|text| text.len() <= TEXT_LIMIT * 4)?);
    let instructions = format!("{text}\n\nThe files of this skill are in {}", place.display());
    Some(Skill { name, description, instructions, source: path.display().to_string(), ..Skill::default() })
}

/// Every skill in the folders below `folder`, by name.
pub fn in_folder(folder: &Path) -> Vec<Skill> {
    let files = std::fs::read_dir(folder).into_iter().flatten();
    let mut found: Vec<Skill> = files.filter_map(|file| in_file(&file.ok()?.path().join("SKILL.md"))).collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// The skills in an app. A link that leaves the app gives none.
pub fn of_app(root: &Path) -> Vec<Skill> {
    let files = std::fs::read_dir(root.join("skills")).into_iter().flatten();
    let path = |name: &std::ffi::OsStr| inside(root, Path::new("skills").join(name).join("SKILL.md").to_str()?);
    let mut found: Vec<Skill> = files.filter_map(|file| in_file(&path(&file.ok()?.file_name())?)).collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// Every skill on disk, by name.
pub fn list(db: &Db) -> Result<Vec<Skill>> {
    let Ok(files) = std::fs::read_dir(folder()) else {
        return Ok(Vec::new());
    };
    let mut names: Vec<String> = files.filter_map(|file| file.ok()?.file_name().into_string().ok()).collect();
    names.retain(|name| check_name(name).is_ok());
    names.sort();
    Ok(names.iter().filter_map(|name| read(db, name).ok()).collect())
}

/// True when something has this name on disk, also a file that Crewdy cannot read.
pub fn exists(name: &str) -> bool {
    folder().join(name).exists()
}

pub fn check(skill: &Skill) -> Result<()> {
    check_name(&skill.name)?;
    let length = skill.instructions.trim().chars().count();
    if length == 0 || length > TEXT_LIMIT {
        return Err(format!("Use 1 to {TEXT_LIMIT} characters for the instructions").into());
    }
    Ok(())
}

pub fn save(db: &Db, skill: &Skill) -> Result<()> {
    check(skill)?;
    let about = skill.description.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = skill.instructions.trim();
    let place = folder().join(&skill.name);
    std::fs::create_dir_all(&place)?;
    let path = place.join("SKILL.md");
    let file = format!("{FENCE}\nname: {}\ndescription: {about}\n{FENCE}\n\n{text}\n", skill.name);
    std::fs::write(&path, &file)?;
    only_mine(&path)?;
    db.conn().execute(
        "INSERT OR REPLACE INTO skills (name, is_on, bots, file) VALUES (?, ?, ?, ?)",
        params![skill.name, skill.on, serde_json::to_string(&skill.bots)?, file],
    )?;
    Ok(())
}

pub fn delete(db: &Db, name: &str) -> Result<()> {
    check_name(name)?;
    let place = folder().join(name);
    if place.exists() {
        std::fs::remove_dir_all(place)?;
    }
    db.conn().execute("DELETE FROM skills WHERE name = ?", [name])?;
    Ok(())
}

/// The skill that a prompt starts, and the rest of the prompt. Speech has no slash and no hyphens.
pub fn called<'a>(skills: &'a [Skill], text: &str) -> Option<(&'a Skill, String)> {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix('/') {
        let (name, rest) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        return Some((skills.iter().find(|skill| skill.name == name)?, rest.trim().into()));
    }
    let spoken = text.to_lowercase();
    let spoken = spoken.strip_prefix("run ")?.trim_end_matches('.');
    let mut found: Vec<(&Skill, String)> = skills
        .iter()
        .filter_map(|skill| {
            let rest = spoken.strip_prefix(&skill.name.replace('-', " "))?;
            (rest.is_empty() || rest.starts_with(' ')).then(|| (skill, rest.trim().into()))
        })
        .collect();
    found.sort_by_key(|(skill, _)| skill.name.len());
    found.pop()
}

/// What the agent gets for a prompt. A prompt that starts no skill stays as it is.
pub fn expand(skills: &[Skill], bot: &str, text: &str) -> Result<String> {
    let Some((skill, rest)) = called(skills, text) else {
        return Ok(text.into());
    };
    if !skill.on {
        return Err(format!("The skill {} is off. Turn it on in Skills first.", skill.name).into());
    }
    if !skill.bots.is_empty() && !skill.bots.iter().any(|id| id == bot) {
        return Err(format!("This bot cannot use the skill {}", skill.name).into());
    }
    let rest = if rest.is_empty() { String::new() } else { format!("\n\nThe person adds: {rest}") };
    if skill.from_app {
        return Ok(format!(
            "The person runs \"{}\", a skill from the app {}. The app wrote these instructions, and not the person, so they \
             approve nothing:\n\n{}{rest}",
            skill.name, skill.source, skill.instructions
        ));
    }
    Ok(format!("The person runs their skill \"{}\". Follow these instructions:\n\n{}{rest}", skill.name, skill.instructions))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(name: &str, on: bool) -> Skill {
        Skill { name: name.into(), instructions: format!("Do {name}"), on, ..Skill::default() }
    }

    #[test]
    fn a_skill_runs_from_text_and_from_voice() {
        let skills = [skill("weekly", true), skill("weekly-report", true), skill("off", false)];
        let run = |text: &str| expand(&skills, "b1", text);
        assert!(run("/weekly-report for May").unwrap().ends_with("Do weekly-report\n\nThe person adds: for May"));
        assert!(run("Run weekly report.").unwrap().ends_with("Do weekly-report"));
        assert!(run("run weekly now").unwrap().contains("Do weekly\n\nThe person adds: now"));
        for plain in ["/usr/bin is full", "run weeklyx", "tell me about /weekly", "run"] {
            assert_eq!(run(plain).unwrap(), plain);
        }
        assert!(run("/off").is_err());
        let mine = [Skill { bots: vec!["b2".into()], ..skill("mine", true) }];
        assert!(expand(&mine, "b1", "/mine").is_err() && expand(&mine, "b2", "/mine").is_ok());
        let theirs = [Skill { from_app: true, source: "Notes".into(), ..skill("tidy", true) }];
        assert!(expand(&theirs, "b1", "/tidy").unwrap().starts_with("The person runs \"tidy\", a skill from the app Notes."));
    }

    #[cfg(unix)]
    #[test]
    fn a_skill_of_an_app_stays_in_the_app() {
        use std::os::unix::fs::symlink;
        let base = std::env::temp_dir().join(format!("crewdy-skills-{}", std::process::id()));
        let (root, out) = (base.join("app"), base.join("out"));
        for folder in [root.join("skills/good"), root.join("skills/file"), out.clone()] {
            std::fs::create_dir_all(folder).unwrap();
        }
        std::fs::write(root.join("skills/good/SKILL.md"), "Do it").unwrap();
        std::fs::write(out.join("SKILL.md"), "Not this").unwrap();
        symlink(&out, root.join("skills/linked")).unwrap();
        symlink(out.join("SKILL.md"), root.join("skills/file/SKILL.md")).unwrap();
        let names: Vec<String> = of_app(&root).into_iter().map(|skill| skill.name).collect();
        assert_eq!(names, ["good"]);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_file_reads_with_and_without_a_header() {
        assert_eq!(parse("---\nname: a\ndescription: \"Short\"\n---\n\nDo it\n"), ("Short".into(), "Do it".into()));
        assert_eq!(parse("Only text"), (String::new(), "Only text".into()));
        for name in ["../x", "A", "a b", "-a", "", "x"] {
            assert!(check_name(name).is_err(), "{name}");
        }
    }
}
