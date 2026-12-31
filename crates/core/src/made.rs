//! Finds the files that a bot made or changed in a turn. No agent tells this in a sure way, because a command can write
//! any file. So Crewdy looks at the work folder before and after the turn.

use crate::attached;
use crate::files::{SHOWN, describe};
use crewdy_protocol::BotFile;
use std::collections::{HashMap, VecDeque};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// A look at the folder stops after this many entries.
const ENTRIES: usize = 5_000;
/// Folders that tools fill with files of others.
const SKIPPED: [&str; 2] = ["node_modules", "target"];

/// How a file was at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stamp {
    size: u64,
    /// The last change of the content, in nanoseconds.
    written: i128,
    /// The last change of any kind. A copy or an unpacked file can have an old `written`, but never an old `changed`.
    changed: i128,
}

/// A look at a work folder: its files, each by its path in the folder.
pub struct Look {
    files: HashMap<String, Stamp>,
    /// The folder has more entries than one look reads.
    cut: bool,
    at: i128,
}

/// The files of a folder. It leaves out a name with a line break, which could look like more than one name in a prompt. It follows no link, and it reads the folders near the top first.
pub fn look(folder: &Path) -> Look {
    let at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_nanos() as i128);
    let (mut files, mut seen, mut waiting) = (HashMap::new(), 0, VecDeque::from([String::new()]));
    while let Some(place) = waiting.pop_front() {
        let mut entries: Vec<_> = std::fs::read_dir(folder.join(&place)).into_iter().flatten().flatten().collect();
        // The same order each time, so two looks at a large folder stop at the same place.
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            seen += 1;
            if seen > ENTRIES {
                return Look { files, cut: true, at };
            }
            let Some(name) = entry.file_name().to_str().filter(|name| !name.starts_with('.') && !name.contains(char::is_control)).map(String::from) else {
                continue;
            };
            let path = if place.is_empty() { name.clone() } else { format!("{place}/{name}") };
            let Ok(about) = entry.metadata() else {
                continue;
            };
            if about.is_dir() && !SKIPPED.contains(&name.as_str()) && path != attached::FOLDER {
                waiting.push_back(path);
            } else if about.is_file() {
                let nanos = |seconds: i64, rest: i64| i128::from(seconds) * 1_000_000_000 + i128::from(rest);
                let (written, changed) = (nanos(about.mtime(), about.mtime_nsec()), nanos(about.ctime(), about.ctime_nsec()));
                files.insert(path, Stamp { size: about.len(), written, changed });
            }
        }
    }
    Look { files, cut: false, at }
}

/// The newest of some files, the newest first.
fn first(folder: &Path, mut files: Vec<(&String, &Stamp)>) -> Vec<BotFile> {
    files.sort_by(|a, b| b.1.changed.cmp(&a.1.changed).then_with(|| a.0.cmp(b.0)));
    files.iter().filter_map(|(path, _)| describe(folder, path).ok()).take(SHOWN).collect()
}

/// The files that are new or different since the look `before`.
pub fn since(folder: &Path, before: &Look) -> Vec<BotFile> {
    let now = look(folder);
    let is_new = |path: &String, stamp: &Stamp| match before.files.get(path) {
        Some(old) => (old.size, old.written) != (stamp.size, stamp.written),
        // The first look did not see every file, so this one can be old.
        None => !before.cut || stamp.changed >= before.at,
    };
    first(folder, now.files.iter().filter(|(path, stamp)| is_new(path, stamp)).collect())
}

pub fn newest(folder: &Path) -> Vec<BotFile> {
    first(folder, look(folder).files.iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::new_folder;

    fn paths(files: &[BotFile]) -> Vec<&str> {
        let mut paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
        paths.sort_unstable();
        paths
    }

    #[test]
    fn a_turn_shows_only_what_it_made_or_changed() {
        let folder = new_folder(&std::env::temp_dir(), "crewdy-made").unwrap();
        let write = |path: &str, text: &str| {
            std::fs::create_dir_all(folder.join(path).parent().unwrap()).unwrap();
            std::fs::write(folder.join(path), text).unwrap();
        };
        write("old.md", "old");
        write("plan.md", "one");
        let before = look(&folder);
        write("plan.md", "one and two");
        write("site/index.html", "<p>");
        for skipped in [".cache/a", ".DS_Store", "node_modules/a.js", "target/a", "attached/a.png", "site/node_modules/b.js", "two\nnames"] {
            write(skipped, "x");
        }
        write("site/attached/c.md", "a folder of the bot");
        std::os::unix::fs::symlink("/etc", folder.join("etc")).unwrap();
        std::os::unix::fs::symlink("/etc/hosts", folder.join("hosts")).unwrap();
        assert_eq!(paths(&since(&folder, &before)), ["plan.md", "site/attached/c.md", "site/index.html"]);
        assert_eq!(newest(&folder).len(), 4);
        assert!(since(&folder, &look(&folder)).is_empty());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_large_folder_gives_no_old_file_as_new() {
        let folder = new_folder(&std::env::temp_dir(), "crewdy-large").unwrap();
        for n in 0..ENTRIES + 20 {
            std::fs::write(folder.join(format!("f{n:05}")), "").unwrap();
        }
        let before = look(&folder);
        assert!(before.cut && before.files.len() == ENTRIES);
        // Without the first files, the look reaches old files that the first one did not see.
        for n in 0..10 {
            std::fs::remove_file(folder.join(format!("f{n:05}"))).unwrap();
        }
        std::fs::write(folder.join("a new one"), "x").unwrap();
        assert_eq!(paths(&since(&folder, &before)), ["a new one"]);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
