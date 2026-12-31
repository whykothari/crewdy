//! The files of the turns: what the person attached to a prompt, and what a bot made. Every file is in the work folder
//! of its bot, and each path from the window or from the database is checked before Crewdy reads it.

use crate::api::Crewdy;
use crate::db::Db;
use crate::history::cut;
use crate::redact::redact;
use crate::state::State;
use crate::turns::FILES;
use crate::{Result, bot_dir, made, only_mine, state_path};
use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use crewdy_protocol::{BotFile, FileView};
use rusqlite::{Connection, params};
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub const PICTURE: &str = "picture";
pub const PDF: &str = "pdf";
pub const TEXT: &str = "text";
const OTHER: &str = "other";
/// The files of a bot that the chat shows under one answer.
pub const SHOWN: usize = 12;
/// The start of a file that tells its type.
const HEAD: u64 = 8 * 1024;
const PICTURE_LIMIT: u64 = 20 * 1024 * 1024;
/// The preview of a text reads and shows this much.
const PREVIEW_BYTES: u64 = 200 * 1024;
const PREVIEW: usize = 20_000;

/// What a file is, from its bytes.
#[derive(Debug, PartialEq)]
pub struct Type {
    pub kind: &'static str,
    pub media: &'static str,
    /// The ends of a name that fit, the usual one first. Empty when each end fits.
    pub ends: &'static [&'static str],
}

const PNG: Type = Type { kind: PICTURE, media: "image/png", ends: &["png"] };
const JPEG: Type = Type { kind: PICTURE, media: "image/jpeg", ends: &["jpg", "jpeg"] };
const GIF: Type = Type { kind: PICTURE, media: "image/gif", ends: &["gif"] };
const WEBP: Type = Type { kind: PICTURE, media: "image/webp", ends: &["webp"] };
const DOCUMENT: Type = Type { kind: PDF, media: "application/pdf", ends: &["pdf"] };
const PLAIN: Type = Type { kind: TEXT, media: "text/plain", ends: &[] };

/// The type of a file from its first bytes, or none for one that Crewdy does not know. The name of a file proves nothing.
pub fn type_of(bytes: &[u8]) -> Option<Type> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(PNG);
    }
    if bytes.starts_with(b"\xff\xd8\xff") {
        return Some(JPEG);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(GIF);
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Some(WEBP);
    }
    if bytes.starts_with(b"%PDF-") {
        return Some(DOCUMENT);
    }
    // The start of a file can end in the middle of a letter.
    let is_text = std::str::from_utf8(bytes).map_or_else(|error| error.error_len().is_none(), |_| true);
    (is_text && !bytes.contains(&0)).then_some(PLAIN)
}

fn kind_of(path: &Path) -> &'static str {
    let mut head = Vec::new();
    let read = File::open(path).and_then(|file| file.take(HEAD).read_to_end(&mut head));
    read.ok().and_then(|_| type_of(&head)).map_or(OTHER, |found| found.kind)
}

/// The work folder of a bot, as its real path.
pub fn folder_of(bot: &str) -> Result<PathBuf> {
    Ok(bot_dir(bot).join(FILES).canonicalize()?)
}

/// The real path of a file in a work folder. A bot can make a link, so the check is on where the path really ends.
pub fn inside(folder: &Path, path: &str) -> Result<PathBuf> {
    let gone = || format!("{path} is not in the folder of this bot any more");
    let real = folder.join(path).canonicalize().map_err(|_| gone())?;
    if !real.starts_with(folder) || !real.is_file() {
        return Err(gone().into());
    }
    Ok(real)
}

/// Opens a file of a work folder. A program of the bot can put a link in the path after the check, so a second check is on the
/// open file.
pub fn open(folder: &Path, path: &str) -> Result<File> {
    let file = File::open(inside(folder, path)?)?;
    let (own, now) = (file.metadata()?, inside(folder, path)?.metadata()?);
    if (own.dev(), own.ino()) != (now.dev(), now.ino()) {
        return Err("The file changed. Try again.".into());
    }
    Ok(file)
}

/// What the window shows about the file `path` of a work folder.
pub fn describe(folder: &Path, path: &str) -> Result<BotFile> {
    let real = inside(folder, path)?;
    let about = real.metadata()?;
    let time = about.modified()?.duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs());
    let name = Path::new(path).file_name().ok_or("This file has no name")?.to_string_lossy().into_owned();
    Ok(BotFile { path: path.into(), name, kind: kind_of(&real).into(), size: about.len(), time })
}

/// Saves the files of a turn. A paused turn goes on later, so the same file can come twice.
pub fn add(db: &Db, turn: i64, made: bool, files: &[BotFile]) -> Result<()> {
    let conn = db.conn();
    for file in files.iter().filter(|file| redact(&file.path) == file.path) {
        conn.execute(
            "INSERT INTO files (turn, made, path, name, kind, size, time) VALUES (?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (turn, made, path) DO UPDATE SET kind = excluded.kind, size = excluded.size, time = excluded.time",
            params![turn, made, file.path, file.name, file.kind, file.size, file.time],
        )?;
    }
    Ok(())
}

/// The files that the person attached to a turn, and the newest ones that the bot made in it.
pub fn of_turn(conn: &Connection, turn: i64) -> Result<(Vec<BotFile>, Vec<BotFile>)> {
    let mut query = conn.prepare("SELECT path, name, kind, size, time FROM files WHERE turn = ? AND made = ? ORDER BY CASE made WHEN 1 THEN -time ELSE id END, id LIMIT ?")?;
    let mut read = |made: bool| -> Result<Vec<BotFile>> {
        let rows = query.query_map(params![turn, made, SHOWN], |row| {
            Ok(BotFile { path: row.get(0)?, name: row.get(1)?, kind: row.get(2)?, size: row.get(3)?, time: row.get(4)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    };
    Ok((read(false)?, read(true)?))
}

/// The start of a text file, and whether there is more.
fn start_of(file: &File) -> Result<(String, bool)> {
    let mut bytes = Vec::new();
    file.take(PREVIEW_BYTES).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    let end = text.char_indices().nth(PREVIEW).map_or(text.len(), |(end, _)| end);
    Ok((text[..end].into(), end < text.len() || file.metadata()?.len() > PREVIEW_BYTES))
}

/// A path in `folder` that no file has: "report.md", then "report-2.md".
pub fn free_name(folder: &Path, name: &str) -> PathBuf {
    let (stem, end) = match name.rsplit_once('.') {
        Some((stem, end)) if !stem.is_empty() => (stem, format!(".{end}")),
        _ => (name, String::new()),
    };
    let mut names = std::iter::once(name.to_string()).chain((2..).map(|count| format!("{stem}-{count}{end}")));
    let free = |path: &PathBuf| std::fs::symlink_metadata(path).is_err();
    names.by_ref().map(|name| folder.join(name)).find(free).expect("the numbers do not end")
}

impl Crewdy {
    /// A file of a bot in the crew: its work folder, and the real path of the file.
    fn file_of(&self, bot: &str, path: &str) -> Result<(PathBuf, PathBuf)> {
        State::load(&state_path())?.bot(bot).ok_or("This bot is not in your crew")?;
        let folder = folder_of(bot).map_err(|_| "This bot has no files yet")?;
        let real = inside(&folder, path)?;
        Ok((folder, real))
    }

    /// The newest files that a bot made.
    pub(crate) fn bot_files(&self, bot: &str) -> Result<Vec<BotFile>> {
        State::load(&state_path())?.bot(bot).ok_or("This bot is not in your crew")?;
        Ok(folder_of(bot).map(|folder| made::newest(&folder)).unwrap_or_default())
    }

    /// A picture as a data URL, or the start of a text. The page policy lets the window load no other address.
    pub(crate) fn view_file(&self, bot: &str, path: &str) -> Result<FileView> {
        let folder = self.file_of(bot, path)?.0;
        let (open, file) = (open(&folder, path)?, describe(&folder, path)?);
        let mut view = FileView { file, ..FileView::default() };
        match view.file.kind.as_str() {
            PICTURE if view.file.size <= PICTURE_LIMIT => {
                let mut bytes = Vec::new();
                open.take(PICTURE_LIMIT).read_to_end(&mut bytes)?;
                let media = type_of(&bytes).ok_or("The file changed. Try again.")?.media;
                view.data = format!("data:{media};base64,{}", BASE64_STANDARD.encode(bytes));
            }
            TEXT => (view.text, view.cut) = start_of(&open)?,
            _ => {}
        }
        Ok(view)
    }

    pub(crate) fn show_file(&self, bot: &str, path: &str) -> Result<()> {
        Ok(self.host.show_in_folder(&self.file_of(bot, path)?.1)?)
    }

    /// Copies a file to the export folder, and returns the path of the copy. The copy is never a program that runs.
    pub(crate) fn save_file(&self, bot: &str, path: &str) -> Result<String> {
        let mut file = open(&self.file_of(bot, path)?.0, path)?;
        let folder = self.host.export_folder();
        std::fs::create_dir_all(&folder)?;
        let name = Path::new(path).file_name().ok_or("This file has no name")?.to_string_lossy().into_owned();
        let copy = free_name(&folder, &name);
        std::io::copy(&mut file, &mut File::create_new(&copy)?)?;
        only_mine(&copy)?;
        Ok(copy.display().to_string())
    }
}

/// The names of files in one line, for a text of the chat.
pub fn names(files: &[BotFile]) -> String {
    cut(&files.iter().map(|file| file.name.as_str()).collect::<Vec<_>>().join(", "), PREVIEW)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{history, new_folder};

    #[test]
    fn the_bytes_say_what_a_file_is() {
        let kind = |bytes: &[u8]| type_of(bytes).map(|found| found.media);
        assert_eq!(kind(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
        assert_eq!(kind(b"\xff\xd8\xff\xe0"), Some("image/jpeg"));
        assert_eq!(kind(b"GIF89a"), Some("image/gif"));
        assert_eq!(kind(b"RIFF\x01\x02\x03\x04WEBPVP8 "), Some("image/webp"));
        assert_eq!(kind(b"RIFF\x01\x02\x03\x00WAVE"), None);
        assert_eq!(kind(b"%PDF-1.7"), Some("application/pdf"));
        assert_eq!(kind("<svg>é</svg>".as_bytes()), Some("text/plain"));
        // A letter that is cut at the end is still text. A wrong byte in the middle is not.
        assert_eq!((kind(b"caf\xc3"), kind(b"caf\xc3 x"), kind(b"a\0b")), (Some("text/plain"), None, None));
    }

    #[test]
    fn a_path_must_end_in_the_folder() {
        let above = new_folder(&std::env::temp_dir(), "crewdy-inside").unwrap();
        let folder = above.join("files");
        std::fs::create_dir_all(folder.join("sub")).unwrap();
        std::fs::write(above.join("secret.txt"), "no").unwrap();
        std::fs::write(folder.join("sub/a.md"), "hi").unwrap();
        std::os::unix::fs::symlink(above.join("secret.txt"), folder.join("link.txt")).unwrap();
        assert_eq!(inside(&folder, "sub/a.md").unwrap(), folder.join("sub/a.md"));
        let secret = above.join("secret.txt").display().to_string();
        for bad in ["../secret.txt", "link.txt", "sub", "", "gone.md", &secret] {
            assert!(inside(&folder, bad).is_err(), "{bad}");
        }
        let file = describe(&folder, "sub/a.md").unwrap();
        assert_eq!((file.name.as_str(), file.kind.as_str(), file.size), ("a.md", TEXT, 2));
        std::fs::remove_dir_all(above).unwrap();
    }

    #[test]
    fn a_copy_never_takes_the_place_of_a_file() {
        let folder = new_folder(&std::env::temp_dir(), "crewdy-free").unwrap();
        assert_eq!(free_name(&folder, "a.md"), folder.join("a.md"));
        std::fs::write(folder.join("a.md"), "1").unwrap();
        std::os::unix::fs::symlink("nowhere", folder.join("a-2.md")).unwrap();
        assert_eq!(free_name(&folder, "a.md"), folder.join("a-3.md"));
        std::fs::write(folder.join("Makefile"), "1").unwrap();
        assert_eq!(free_name(&folder, "Makefile"), folder.join("Makefile-2"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_turn_keeps_its_files_until_it_goes() {
        let db = Db::in_memory();
        let turn = history::add(&db, "b1", "b1", "user", "look", "done").unwrap();
        let file = |path: &str, time: u64| BotFile { path: path.into(), name: path.into(), kind: TEXT.into(), size: 1, time };
        add(&db, turn, false, &[file("attached/z.md", 9), file("attached/a.md", 9)]).unwrap();
        add(&db, turn, true, &(0..20).map(|n| file(&format!("{n}.md"), n)).collect::<Vec<_>>()).unwrap();
        add(&db, turn, true, &[file("3.md", 99)]).unwrap();
        let found = history::turn(&db, turn).unwrap().1;
        assert_eq!(names(&found.attached), "attached/z.md, attached/a.md");
        assert_eq!((found.made.len(), found.made[0].path.as_str(), found.made[1].path.as_str()), (SHOWN, "3.md", "19.md"));
        history::remove(&db, "b1").unwrap();
        let left: i64 = db.conn().query_row("SELECT count(*) FROM files", [], |row| row.get(0)).unwrap();
        assert_eq!(left, 0);
    }
}
