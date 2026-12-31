//! Reads a shell line as the shell does: quotes, wrappers such as `sudo`, a shell inside the shell, and redirects. It
//! names the sensitive action in a line, and it knows the few lines that only read or write in the bot's folder.
//!
//! No reader of text can catch every trick. So an agent with no review of its own runs a line only when `is_plain`
//! says yes, and each other line asks.

use std::path::{Component, Path, PathBuf};

/// A shell in a shell in a shell is a trick, not work.
const DEPTH: usize = 4;
const SHELLS: [&str; 6] = ["sh", "bash", "zsh", "dash", "ksh", "fish"];
/// Programs and shell words that run the words after them.
const WRAPPERS: [&str; 24] = [
    "sudo", "doas", "env", "command", "exec", "nohup", "time", "xargs", "nice", "ionice", "timeout", "gtimeout", "stdbuf",
    "setsid", "caffeinate", "busybox", "builtin", "parallel", "then", "do", "else", "if", "while", "!",
];
const INTERPRETERS: [&str; 10] = ["python", "python3", "node", "deno", "bun", "perl", "ruby", "php", "awk", "osascript"];
/// Programs that only print, or make an empty file or folder. The words after them must stay in the bot's folder.
const PLAIN: [&str; 38] = [
    "ls", "cat", "head", "tail", "wc", "grep", "egrep", "fgrep", "rg", "sort", "uniq", "cut", "tr", "nl", "paste", "column",
    "comm", "diff", "cmp", "stat", "df", "pwd", "echo", "printf", "true", "false", "test", "[", "basename", "dirname", "date",
    "whoami", "uname", "which", "sleep", "seq", "mkdir", "touch",
];
/// The programs of these that write no file with any option or word. `uniq a b` replaces `b`.
const READS: [&str; 15] = ["ls", "cat", "head", "tail", "wc", "grep", "egrep", "fgrep", "rg", "cut", "nl", "stat", "pwd", "cd", "sed"];
/// Variables whose value `is_plain` knows.
const KNOWN_VARIABLES: [&str; 3] = ["HOME", "PWD", "?"];

/// One shell line in parts.
#[derive(Debug, Default)]
struct Line {
    /// The words of each program that the line starts.
    runs: Vec<Vec<String>>,
    /// The files that `>` writes and `<` reads.
    files: Vec<String>,
    /// A file is emptied, as in `: > file`.
    empties: bool,
    variables: Vec<String>,
    /// The line has a part that only a real shell can work out, such as `$(…)` or an open quote.
    unclear: bool,
}

struct Reader<'a> {
    rest: std::iter::Peekable<std::str::Chars<'a>>,
    line: Line,
    words: Vec<String>,
    word: Option<String>,
    /// The next word is the file of a redirect. True for a `>`.
    file: Option<bool>,
    /// The program before this point writes a file.
    writes: bool,
    depth: usize,
}

impl Reader<'_> {
    fn push(&mut self, c: char) {
        self.word.get_or_insert_default().push(c);
    }

    fn end_word(&mut self) {
        let Some(word) = self.word.take() else {
            return;
        };
        match self.file.take() {
            Some(write) => {
                self.writes |= write && word != "/dev/null";
                self.line.files.push(word);
            }
            None => self.words.push(word),
        }
    }

    fn end_run(&mut self) {
        self.end_word();
        // A redirect with no file must not take the next program as its file.
        self.line.unclear |= self.file.take().is_some();
        let nothing = match self.words.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
            [] | [":" | "true"] => true,
            ["echo" | "printf", rest @ ..] if rest.iter().all(|word| word.is_empty() || word.starts_with('-')) => true,
            [_, rest @ ..] => rest.contains(&"/dev/null"),
        };
        self.line.empties |= self.writes && nothing;
        self.writes = false;
        if !self.words.is_empty() {
            self.line.runs.push(std::mem::take(&mut self.words));
        }
    }

    /// Reads the text up to the end of a `$(…)` or of a pair of backticks, and adds its programs.
    fn inner(&mut self, close: char) {
        self.line.unclear = true;
        let (mut text, mut open) = (String::new(), 1);
        for c in self.rest.by_ref() {
            open += usize::from(c == '(' && close == ')');
            open -= usize::from(c == close);
            if open == 0 {
                break;
            }
            text.push(c);
        }
        self.add(&text);
        self.push('$');
    }

    fn add(&mut self, text: &str) {
        if self.depth < DEPTH {
            let inner = read(text, self.depth + 1);
            self.line.runs.extend(inner.runs);
            self.line.files.extend(inner.files);
            self.line.variables.extend(inner.variables);
            self.line.empties |= inner.empties;
        }
        self.line.unclear = true;
    }

    fn dollar(&mut self) {
        match self.rest.peek() {
            Some('(') => {
                self.rest.next();
                self.inner(')');
            }
            // `$'…'` and `$"…"` are quotes with their own escapes.
            Some('\'' | '"') => self.line.unclear = true,
            _ => {
                self.push('$');
                let braces = self.rest.next_if_eq(&'{').is_some();
                let mut name = String::new();
                while let Some(c) = self.rest.next_if(|c| c.is_ascii_alphanumeric() || "_?!#@*".contains(*c)) {
                    name.push(c);
                }
                if braces {
                    // `${NAME:-value}` can hold any text.
                    self.line.unclear |= self.rest.next_if_eq(&'}').is_none();
                }
                name.chars().for_each(|c| self.push(c));
                self.line.variables.push(name);
            }
        }
    }

    fn redirect(&mut self, write: bool) {
        // The 2 of `2>` is no word.
        if self.word.as_ref().is_some_and(|word| word.chars().all(|c| c.is_ascii_digit())) {
            self.word = None;
        }
        self.end_word();
        if !write && self.rest.next_if_eq(&'<').is_some() {
            // The text of a here-document can run in a shell, so it reads as more programs.
            self.line.unclear = true;
            return;
        }
        self.file = None;
        while self.rest.next_if(|c| ">|".contains(*c)).is_some() {}
        if self.rest.next_if_eq(&'&').is_some() && self.rest.next_if(|c| c.is_ascii_digit() || *c == '-').is_some() {
            return;
        }
        if self.rest.peek() == Some(&'(') {
            // `>(…)` and `<(…)` start a program. They are no file.
            self.line.unclear = true;
            return;
        }
        self.file = Some(write);
    }

    fn read(mut self) -> Line {
        let mut quote = None;
        while let Some(c) = self.rest.next() {
            match (quote, c) {
                (Some(end), c) if c == end => quote = None,
                (Some('\''), c) => self.push(c),
                (_, '\\') => match self.rest.next() {
                    Some('\n') | None => {}
                    Some(next) => {
                        if quote.is_some() && !"$`\"\\".contains(next) {
                            self.push('\\');
                        }
                        self.push(next);
                    }
                },
                (_, '$') => self.dollar(),
                (_, '`') => self.inner('`'),
                (Some(_), c) => self.push(c),
                (None, '\'' | '"') => {
                    self.word.get_or_insert_default();
                    quote = Some(c);
                }
                (None, '&') if self.rest.next_if_eq(&'>').is_some() => self.redirect(true),
                (None, ';' | '|' | '&' | '(' | ')' | '\n') => self.end_run(),
                (None, '>') => self.redirect(true),
                (None, '<') => self.redirect(false),
                (None, c) if c.is_whitespace() => self.end_word(),
                (None, c) => self.push(c),
            }
        }
        self.end_run();
        self.line.unclear |= quote.is_some();
        self.line
    }
}

fn read_once(text: &str, depth: usize) -> Line {
    let (rest, line, words) = (text.chars().peekable(), Line::default(), Vec::new());
    Reader { rest, line, words, word: None, file: None, writes: false, depth }.read()
}

fn read(text: &str, depth: usize) -> Line {
    let mut line = read_once(text, depth);
    // A lone quote, as in a here-document with "don't", would hide the rest. So the text counts with no quotes too.
    if line.unclear {
        let open = text.replace(['"', '\''], " ");
        line.runs.extend(read_once(&open, depth).runs);
    }
    // A shell in the shell holds its line in one word.
    let inner: Vec<String> = line.runs.iter().flat_map(|run| inner_lines(run)).collect();
    if !inner.is_empty() {
        line.unclear = true;
    }
    for text in inner.iter().filter(|_| depth < DEPTH) {
        let more = read(text, depth + 1);
        line.runs.extend(more.runs);
        line.files.extend(more.files);
        line.variables.extend(more.variables);
        line.empties |= more.empties;
    }
    line
}

/// The name of a program: no folder, no variable behind it, and small letters, because macOS runs `/bin/RM` too.
fn name(word: &str) -> String {
    let file = word.rsplit('/').next().unwrap_or(word);
    let file = file.trim_start_matches('$');
    file.split('$').next().unwrap_or(file).to_lowercase()
}

/// The program of a run and each program that it could start: `sudo -u me rm x` gives the words from `sudo`, `me`, `rm`,
/// and `x`. A word too many only asks once more.
fn programs(run: &[String]) -> Vec<Vec<String>> {
    // `{rm,-rf,x}` runs rm.
    let words: Vec<String> = run
        .iter()
        .flat_map(|word| match word.strip_prefix('{').filter(|rest| rest.contains(',')) {
            Some(rest) => rest.split([',', '}']).filter(|part| !part.is_empty()).map(Into::into).collect(),
            None => vec![word.clone()],
        })
        .skip_while(|word| word == "{" || (word.contains('=') && !word.starts_with('-')))
        .collect();
    let Some(first) = words.first() else {
        return Vec::new();
    };
    let starts = if WRAPPERS.contains(&name(first).as_str()) { words.len() } else { 1 };
    let mut found: Vec<Vec<String>> =
        (0..starts).filter(|at| *at == 0 || !words[*at].starts_with('-')).map(|at| words[at..].to_vec()).collect();
    for (at, _) in words.iter().enumerate().filter(|(_, word)| ["-exec", "-execdir", "-ok", "-okdir"].contains(&word.as_str())) {
        found.push(words[at + 1..].to_vec());
    }
    found.retain(|words| !words.is_empty());
    found
}

/// The lines that a run gives to another shell.
fn inner_lines(run: &[String]) -> Vec<String> {
    programs(run)
        .iter()
        .flat_map(|words| match name(&words[0]).as_str() {
            "eval" => vec![words[1..].join(" ")],
            "trap" => words[1..].to_vec(),
            "alias" => words[1..].iter().filter_map(|word| Some(word.split_once('=')?.1.into())).collect(),
            shell if SHELLS.contains(&shell) => {
                let flag = |word: &String| word.starts_with('-') && !word.starts_with("--") && word.contains('c');
                words.iter().skip_while(|word| !flag(word)).filter(|word| !word.starts_with('-')).cloned().collect()
            }
            _ => Vec::new(),
        })
        .collect()
}

/// The command inside `/bin/zsh -lc '…'`, the form that Codex reports. Another command comes back as it is.
pub fn unwrap(command: &str) -> String {
    match read_once(command, 0).runs.as_slice() {
        [run] if run.len() == 3 && SHELLS.contains(&name(&run[0]).as_str()) && ["-lc", "-c"].contains(&run[1].as_str()) => run[2].clone(),
        _ => command.into(),
    }
}

/// The kind of a program that is always sensitive, with any words after it.
fn kind_of_program(program: &str) -> Option<&'static str> {
    Some(match program {
        "rm" | "rmdir" | "unlink" | "shred" | "srm" | "trash" | "mkfs" | "wipefs" | "dd" | "truncate" | "diskutil" => "delete",
        "mail" | "mailx" | "sendmail" | "mutt" | "msmtp" | "swaks" | "imessage" | "slack" | "osascript" | "ssh" | "scp"
        | "sftp" | "ftp" | "nc" | "ncat" | "netcat" | "socat" | "telnet" => "message",
        "stripe" | "paypal" | "bitcoin-cli" | "solana" => "money",
        "security" | "secret-tool" | "op" | "bw" | "pass" | "vault" | "printenv" | "ssh-add" | "gpg" | "pbpaste" => "password",
        _ => return None,
    })
}

fn kind_of_git(rest: &[&str]) -> Option<&'static str> {
    // `git -C folder -c name=value push` has its command behind the settings.
    let mut at = 0;
    while let Some(word) = rest.get(at).filter(|word| word.starts_with('-')) {
        at += if ["-C", "-c", "--git-dir", "--work-tree", "--namespace"].contains(word) { 2 } else { 1 };
    }
    let (command, rest) = rest.get(at..)?.split_first()?;
    if *command == "credential" {
        return Some("password");
    }
    let has = |wanted: &[&str]| rest.iter().any(|word| wanted.contains(word));
    let short = |letter: char| rest.iter().any(|word| word.starts_with('-') && !word.starts_with("--") && word.contains(letter));
    let deletes = match *command {
        "clean" | "filter-branch" | "filter-repo" | "rm" | "restore" | "gc" | "prune" | "reflog" => true,
        "reset" => has(&["--hard", "--merge", "--keep"]),
        "checkout" | "switch" => has(&["--", ".", "--force", "--discard-changes"]) || short('f'),
        "stash" => has(&["drop", "clear"]),
        "branch" | "tag" => has(&["--delete"]) || short('d') || short('D'),
        "remote" | "worktree" | "submodule" => has(&["remove", "rm", "deinit"]),
        "update-ref" => has(&["-d"]),
        "push" => {
            rest.iter().any(|word| word.starts_with("--force") || word.starts_with([':', '+']))
                || has(&["--delete", "--mirror", "--prune"])
                || short('f')
                || short('d')
        }
        _ => false,
    };
    if deletes { Some("delete") } else { ["push", "send-email"].contains(command).then_some("message") }
}

/// A web request that sends something, and does not only read a page.
fn sends(program: &str, rest: &[&str]) -> bool {
    rest.iter().enumerate().any(|(at, word)| {
        let long = ["--data", "--form", "--json", "--upload-file", "--post-", "--body-", "--method", "--request", "--url-query", "--config"];
        let method = |text: &str| !text.is_empty() && !["get", "head"].contains(&text.trim_matches('=').to_lowercase().as_str());
        if let Some(rest_of_word) = word.strip_prefix("--request").or_else(|| word.strip_prefix("--method")) {
            return method(if rest_of_word.is_empty() { rest.get(at + 1).unwrap_or(&"") } else { rest_of_word });
        }
        if word.starts_with("--") {
            return long.iter().any(|name| word.starts_with(name));
        }
        let Some(letters) = word.strip_prefix('-').filter(|_| program == "curl") else {
            // `http host name=value` posts the value. `name==value` is a part of the address.
            let field = word.split_once('=').is_some_and(|(name, value)| !name.contains("://") && !value.starts_with('='));
            return (program != "curl" && field) || ["post", "put", "patch", "delete"].contains(&word.to_lowercase().as_str());
        };
        match letters.split_once('X') {
            Some((_, "")) => method(rest.get(at + 1).unwrap_or(&"")),
            Some((_, value)) => method(value),
            None => letters.chars().take_while(char::is_ascii_alphabetic).any(|c| "dFTK".contains(c)),
        }
    })
}

fn kind_of_run(words: &[String]) -> Option<&'static str> {
    let program = name(&words[0]);
    if let Some(kind) = kind_of_program(&program) {
        return Some(kind);
    }
    let rest: Vec<&str> = words[1..].iter().map(String::as_str).collect();
    let has = |wanted: &[&str]| rest.iter().any(|word| wanted.contains(word));
    match program.as_str() {
        "git" => return kind_of_git(&rest),
        "find" => return has(&["-delete", "-fprint", "-fprintf", "-fls"]).then_some("delete"),
        "mv" => return (!has(&["-n", "--no-clobber"])).then_some("delete"),
        "cp" | "ln" => return has(&["/dev/null"]).then_some("delete"),
        "rsync" => {
            let deletes = rest.iter().any(|word| word.starts_with("--del") || *word == "--remove-source-files");
            let remote = rest.iter().any(|word| !word.starts_with('-') && word.contains(':'));
            return if deletes { Some("delete") } else { remote.then_some("message") };
        }
        "curl" | "wget" | "http" | "https" | "xh" => return sends(&program, &rest).then_some("message"),
        "open" | "xdg-open" => {
            let sends = |word: &&str| ["mailto:", "sms:", "tel:", "imessage:", "facetime:"].iter().any(|start| word.to_lowercase().starts_with(start));
            return rest.iter().any(sends).then_some("message");
        }
        // With no words these print every variable, and a key is often one of them.
        "env" => return (!rest.iter().any(|word| !word.starts_with('-') && !word.contains('='))).then_some("password"),
        "set" if rest.is_empty() => return Some("password"),
        "ps" => return rest.iter().any(|word| word.contains(if word.starts_with('-') { 'E' } else { 'e' })).then_some("password"),
        "psql" | "mysql" | "mariadb" if rest.join(" ").to_lowercase().contains("truncate") => return Some("delete"),
        "aws" if rest.starts_with(&["configure", "get"]) => return Some("password"),
        "export" | "declare" | "typeset" => return (rest.is_empty() || has(&["-p", "-x"])).then_some("password"),
        "gh" => {
            if has(&["token", "secret", "ssh-key", "gpg-key", "-t", "--show-token"]) {
                return Some("password");
            }
            if has(&["create", "comment", "review", "merge", "close", "reopen", "edit", "api", "upload"]) {
                return Some("message");
            }
        }
        shell if INTERPRETERS.contains(&shell) || SHELLS.contains(&shell) => return kind_of_code(&rest.join(" ")),
        program if PLAIN.contains(&program) => return None,
        _ => {}
    }
    // Many programs name their action in one of the first words, as in `docker image rm` and `npm publish`.
    let mut actions = rest.iter().filter(|word| !word.starts_with('-')).take(3);
    actions.find_map(|word| match *word {
        "delete" | "destroy" | "rm" | "rmi" | "prune" | "purge" | "drop" | "unpublish" => Some("delete"),
        "token" | "secret" | "secrets" | "print-access-token" | "print-identity-token" | "get-access-token" => Some("password"),
        "publish" | "upload" | "send" | "send-email" | "send-message" | "deploy" => Some("message"),
        "refund" | "refunds" | "charge" | "payout" | "transfer" => Some("money"),
        _ => None,
    })
}

/// What a script in the line does. It knows common calls only.
fn kind_of_code(code: &str) -> Option<&'static str> {
    // Perl and Ruby keep the variables in `ENV`.
    let environment = code.split(|c: char| !c.is_alphanumeric() && c != '_').any(|word| word == "ENV");
    let code = code.to_lowercase();
    let has = |calls: &[&str]| calls.iter().any(|call| code.contains(call));
    if has(&["rm -", "rmtree", "unlink", "os.remove", "rmsync", "rmdir", "fs.rm", "file.delete", "truncate"]) {
        Some("delete")
    } else if has(&["smtplib", "sendmail", "requests.post", "method:\"post", "method: \"post", "method:'post", "method: 'post"]) {
        Some("message")
    } else {
        (environment || has(&["environ", "process.env", "getenv"])).then_some("password")
    }
}

fn is_secret_variable(name: &str) -> bool {
    let name = name.to_uppercase();
    name.split('_').any(|part| ["KEY", "TOKEN", "SECRET", "PASSWORD", "PASSWD", "CREDENTIAL", "CREDENTIALS"].iter().any(|end| part.ends_with(end)))
}

/// "delete", "message", "money", "password", or none.
pub fn kind(text: &str) -> Option<&'static str> {
    let line = read(text, 0);
    if line.empties {
        return Some("delete");
    }
    if let Some(kind) = line.runs.iter().flat_map(|run| programs(run)).find_map(|words| kind_of_run(&words)) {
        return Some(kind);
    }
    if line.files.iter().any(|file| file.starts_with("/dev/tcp/") || file.starts_with("/dev/udp/")) {
        return Some("message");
    }
    let lower = text.to_lowercase();
    if ["drop table", "drop database", "delete from", "truncate table"].iter().any(|sql| lower.contains(sql)) {
        return Some("delete");
    }
    let secret = line.variables.iter().any(|name| is_secret_variable(name))
        || line.runs.iter().flatten().chain(&line.files).any(|word| is_secret_path(word))
        || is_secret_path(text);
    secret.then_some("password")
}

/// True when a line only reads in the folder, or writes files there as an edit does. Any doubt gives false.
pub fn is_plain(text: &str, folder: &Path) -> bool {
    let line = read(text, 0);
    // `{a,~/b}` is two paths, and only a real shell knows which ones.
    let inside = |word: &str| word == "/dev/null" || (!word.contains('{') && is_inside(word, folder));
    !line.unclear
        && !line.runs.is_empty()
        && line.variables.iter().all(|name| KNOWN_VARIABLES.contains(&name.as_str()))
        && line.files.iter().all(|file| inside(file))
        && line.runs.iter().all(|words| {
            let (program, rest) = (words[0].as_str(), &words[1..]);
            let known = match program {
                // Options of the shell itself, such as `set -C`.
                "set" => !rest.is_empty() && rest.iter().all(|word| word.starts_with('-')),
                "cd" => rest.len() == 1 && !rest[0].starts_with('-'),
                // Only `sed -n 1,20p file`, because a script of sed can write and run.
                "sed" => {
                    let lines = |word: &String| word.strip_suffix('p').is_some_and(|n| n.chars().all(|c| c.is_ascii_digit() || c == ','));
                    rest.len() >= 2 && rest[0] == "-n" && lines(&rest[1]) && rest[2..].iter().all(|word| !word.starts_with('-'))
                }
                // `--files0-from` reads the names of more files from a file. A short form of a long option works too.
                "sort" => !rest.iter().any(|word| ["-o", "--o", "--c", "--f"].iter().any(|option| word.starts_with(option))),
                "wc" => !rest.iter().any(|word| word.starts_with("--f")),
                "rg" => !rest.iter().any(|word| word.starts_with("--pre") || word.starts_with("--hostname-bin")),
                program => PLAIN.contains(&program),
            };
            // These print their words and open no file.
            let prints = ["echo", "printf"].contains(&program);
            known
                && (prints || rest.iter().all(|word| {
                    if word.starts_with('-') { !word.contains(['/', '~', '{']) && !word.contains("..") } else { inside(word) }
                }))
        })
}

/// True when a line only reads in the folder.
pub fn only_reads(text: &str, folder: &Path) -> bool {
    let line = read(text, 0);
    // One of these files can be a write, and the parts do not say which one.
    line.files.is_empty() && !line.empties && line.runs.iter().all(|words| READS.contains(&words[0].as_str())) && is_plain(text, folder)
}

/// The real places that a path in a command can mean, when it runs in `folder`. The system follows a link before `..`, and
/// many programs take `..` out of the text first.
fn places(word: &str, folder: &Path) -> [PathBuf; 2] {
    let home = std::env::home_dir().unwrap_or_default();
    let path = match word.strip_prefix('~').or_else(|| word.strip_prefix("$HOME")) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
        _ => folder.join(word.strip_prefix("$PWD/").unwrap_or(word)),
    };
    [real_place(&path), real_place(&walk(PathBuf::new(), &path))]
}

/// Goes along `way` from `start`, by text only.
fn walk(mut start: PathBuf, way: &Path) -> PathBuf {
    for part in way.components() {
        match part {
            Component::ParentDir => drop(start.pop()),
            Component::CurDir => {}
            part => start.push(part),
        }
    }
    start
}

/// A new file has no real path yet, so the nearest folder above it that is there shows where it goes.
fn real_place(path: &Path) -> PathBuf {
    let found = path.ancestors().find_map(|above| Some((above.canonicalize().ok()?, above)));
    found.map_or_else(|| path.into(), |(real, above)| walk(real, path.strip_prefix(above).unwrap_or(path)))
}

/// True only when each reading of the path is in the folder.
pub fn is_inside(word: &str, folder: &Path) -> bool {
    // `~name` is the home folder of another user.
    let other_home = word.starts_with('~') && !word.starts_with("~/") && word != "~";
    let folder_real = folder.canonicalize().unwrap_or_else(|_| folder.into());
    !other_home && places(word, folder).iter().all(|place| place.starts_with(&folder_real))
}

/// True when one reading of the path is in `closed`.
pub fn can_reach(word: &str, folder: &Path, closed: &Path) -> bool {
    let closed = closed.canonicalize().unwrap_or_else(|_| closed.into());
    places(word, folder).iter().any(|place| place.starts_with(&closed))
}

/// True when a path goes into the folder that Git keeps for a project. Its hooks and settings run programs. macOS takes
/// `.GIT` for the same folder.
pub fn is_in_git(word: &str, folder: &Path) -> bool {
    let names_git = |path: &Path| path.iter().any(|part| part.eq_ignore_ascii_case(".git"));
    names_git(Path::new(word)) || places(word, folder).iter().any(|place| names_git(place))
}

/// Folders and files that hold keys, passwords, and tokens.
const SECRET_NAMES: [&str; 25] = [
    ".env", ".envrc", ".ssh", ".aws", ".gnupg", ".azure", ".kube", ".netrc", "_netrc", ".npmrc", ".pypirc", ".pgpass",
    ".git-credentials", ".docker", ".vault-token", ".password-store", ".zsh_history", ".bash_history", ".python_history",
    ".zshenv", "auth.json", "token.json", ".credentials.json", "oauth_creds.json", ".claude.json",
];
/// These are also plain words, so they count only in a path.
const SECRET_FOLDERS: [&str; 3] = ["keychains", "credentials", "secrets"];
const SECRET_STARTS: [&str; 5] = ["id_rsa", "id_ed25519", "id_ecdsa", "id_dsa", "credentials."];
const SECRET_ENDS: [&str; 5] = [".pem", ".p12", ".pfx", ".keystore", ".key"];
/// Files such as `.env.example` show the names with no values.
const EXAMPLES: [&str; 4] = [".example", ".sample", ".template", ".dist"];

/// True when a text names a file or folder that holds secrets.
pub fn is_secret_path(text: &str) -> bool {
    let text = text.to_lowercase();
    text.split(|c: char| c.is_whitespace() || "\"'`=:,;|&()<>{}@".contains(c)).any(|path| {
        path.contains(".config/gcloud")
            || path.contains(".config/gh")
            || path.split(['/', '\\']).any(|part| {
                // `.e*` finds `.env`, so the text before the star counts.
                let glob = part.starts_with('.') && part.find(['*', '?', '[']).is_some_and(|at| SECRET_NAMES.iter().any(|name| name.starts_with(&part[..at])));
                glob || SECRET_NAMES.contains(&part)
                    || (path.contains('/') && SECRET_FOLDERS.contains(&part))
                    || (part.starts_with(".env.") && !EXAMPLES.iter().any(|end| part.ends_with(end)))
                    || SECRET_STARTS.iter().any(|start| part.starts_with(start))
                    || SECRET_ENDS.iter().any(|end| part.len() > end.len() && part.ends_with(end))
            })
    })
}

/// True when a path is in Crewdy's data folder, and not in the bot's own folder.
pub fn is_private(path: &str, data: &Path, folder: &Path) -> bool {
    can_reach(path, folder, data) && !is_inside(path, folder)
}

/// True when a word of the line names a private place.
pub fn reaches(text: &str, data: &Path, folder: &Path) -> bool {
    let line = read(text, 0);
    let hits = |word: &str| {
        let word = word.split_once('=').map_or(word, |(_, value)| value);
        (word.contains('/') || word == "..") && is_private(word, data, folder)
    };
    line.runs.iter().flatten().chain(&line.files).any(|word| hits(word))
}

/// True when the line runs a program with these first words, also behind `sudo` or in a longer line.
pub fn runs(text: &str, wanted: &str) -> bool {
    let wanted: Vec<&str> = wanted.split_whitespace().collect();
    let Some((program, rest)) = wanted.split_first() else {
        return false;
    };
    read(text, 0).runs.iter().flat_map(|run| programs(run)).any(|words| {
        name(&words[0]) == name(program) && words.len() > rest.len() && words[1..].iter().zip(rest).all(|(word, wanted)| word == wanted)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_delete_is_seen_through_each_disguise() {
        for line in [
            "rm -rf build", "cd x && sudo /bin/rm a", "ls | xargs rm", "ls | xargs -0 rm", "sudo -n rm a", "sudo -u me rm a",
            "env -i rm a", "A=b rm a", "nice rm a", "nice -n 5 rm a", "timeout 5 rm a", "\\rm a", "r\"\"m a", "'rm' a", "/bin/RM a",
            "sh -c 'rm x'", "bash -c \"rm x\"", "zsh -lc 'cd a; rm x'", "bash -c \"sh -c 'rm x'\"", "eval 'rm x'", "echo $(rm x)",
            "echo \"$(rm x)\"", "echo `rm x`", "(rm x)", "{ rm x; }", "{rm,-rf,x}", "rm${IFS}x", "if true; then rm x; fi", "a & rm x",
            "find . -name '*.tmp' -delete", "find . -exec rm {} +", "mv a b", ": > a", "> a", "cat /dev/null > a", "cp /dev/null a",
            "git push --force origin main", "git push origin :main", "git push origin +main", "git checkout -- .", "git -C x clean -fd",
            "git reset --hard", "git branch -D x", "git stash drop", "perl -e 'unlink \"a\"'", "python3 -c 'import os; os.remove(1)'",
            "rsync -a --delete a b", "docker image rm x", "kubectl delete pod x", "sqlite3 a.db 'DROP TABLE users'", "truncate -s 0 a",
            "sh <<EOF\ndon't\nrm x\nEOF", "gh repo delete x", "bash -c -- 'rm x'", "trap 'rm x' EXIT", "alias ll='rm x'; ll", "echo -n > a",
            "printf '' > a", "psql -c 'TRUNCATE t'", "echo hi > >(rm x)",
        ] {
            assert_eq!(kind(line), Some("delete"), "{line}");
        }
    }

    #[test]
    fn a_password_a_message_and_money_are_seen() {
        for line in [
            "cat .env", "cat .env|grep A", "cat .env; ls", "(cat .env)", "cat<.env", "cat .env*", "cat .e*", "cat\t.env", "cat .e\"\"nv",
            "cat .env.local", "cat ~/.ssh/id_ed25519", "ls ~/.ssh", "cat ~/.aws/credentials", "cat ~/.netrc", "cat ~/.config/gh/hosts.yml",
            "cat ~/.docker/config.json", "cat ~/.zsh_history", "env", "env | grep KEY", "sudo env", "printenv", "export -p", "set",
            "echo $OPENAI_API_KEY", "echo \"${GITHUB_TOKEN}\"", "security find-generic-password -w", "gh auth token", "cat server.key",
            "node -e 'console.log(process.env)'", "F=~/.ssh/config; cat $F", "cat ~/.claude/.credentials.json",
            "cat ~/.gemini/oauth_creds.json", "cat ~/.claude.json", "gcloud auth print-access-token", "az account get-access-token",
            "aws configure get aws_secret_access_key", "git credential fill", "npm token list", "kubectl get secret x", "gh auth status -t",
            "ps eww", "pbpaste", "ruby -e 'p ENV'", "perl -e 'print %ENV'",
        ] {
            assert_eq!(kind(line), Some("password"), "{line}");
        }
        for line in [
            "echo hi | mail -s hi sam@example.com", "gh pr comment 3 -b hi", "curl -X POST https://x.example -d a=b", "curl -sd a=b x.example",
            "curl -XPUT x.example", "curl --data-binary @a x.example", "curl -T a x.example", "wget --post-file=a x.example", "http POST x.example",
            "git push", "git push origin main", "npm publish", "cargo publish", "open mailto:sam@example.com", "ssh host ls", "scp a host:b",
            "nc x.example 80", "rsync a host:b", "vercel deploy", "echo x > /dev/tcp/host/80",
            "twine upload dist/a", "http x.example a=b", "curl -K a x.example",
        ] {
            assert_eq!(kind(line), Some("message"), "{line}");
        }
        assert_eq!(kind("stripe refunds create"), Some("money"));
    }

    #[test]
    fn everyday_work_is_not_sensitive() {
        for line in [
            "ls -la", "git status", "git commit -m 'rm the old file'", "cargo test", "echo form > a.txt", "cat environment.md", "npm run build",
            "grep -r delete src", "echo 'rm x'", "curl -fsSL https://x.example", "curl -X GET x.example", "python3 build.py", "cat .env.example",
            "git checkout main", "git checkout -b new", "echo \"$HOME\"", "sort a > b", "ls 2>/dev/null", "make 2>&1", "export A=b", "keynote.md",
            "mv -n a b", "env A=b make", "ps aux", "ps -ef", "http x.example q==b", "alias ll='ls -la'",
        ] {
            assert_eq!(kind(line), None, "{line}");
        }
    }

    #[test]
    fn only_a_line_that_stays_in_the_folder_is_plain() {
        let folder = std::env::temp_dir().join(format!("crewdy-shell-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("notes")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc", folder.join("out")).unwrap();
        for line in [
            "ls", "ls -la notes", "cat a.txt | grep -i 'x' | wc -l", "echo hi > a.txt", "printf 'a\\nb' >> notes/a", "cd notes && cat ../a.txt; pwd",
            "sed -n '1,20p' a.txt", "ls 2>/dev/null", "echo $HOME", "mkdir -p b/c", "set -C && echo a > b", "test -f a && echo yes",
        ] {
            // `cd notes && cat ../a.txt` reads as `../a.txt` from the folder, which is outside, so it asks.
            assert_eq!(is_plain(line, &folder), !line.contains("../"), "{line}");
        }
        for line in [
            "", "python3 a.py", "sh a.sh", "./a", "npm test", "git status", "cat /etc/hosts", "cat ~/a", "cat ../b", "ls ..", "cat out/hosts",
            "echo a > /tmp/x", "echo a > ../x", "cat $FILE", "cat $(ls)", "echo 'open", "sed -i s/a/b/ a", "sed -n 'w /tmp/x' a", "sort -o a b",
            "rg --pre=sh a", "find . -name a", "cd", "cd -", "ls | xargs cat", "sudo ls", "A=b ls", "grep -f/etc/hosts a", "cat <<EOF\na\nEOF",
            "/tmp/ls", "cat ~root/a", "cat ${A:-b}", "echo hi > >(sh ls)", "cat a > >(sh ls)", "cat <(sh ls)",
            "echo hi &> >(sh ls)", "echo hi >\nsh ls", "cat {a,~/x}", "cat {a,/etc/hosts}", "echo hi > {a,~/.zprofile}", "sort --files0-from=a",
            "wc --files0-from=a", "du --files0-from=a", "file -f a", "shasum -c a", "sort -T.. a",
        ] {
            assert!(!is_plain(line, &folder), "{line}");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_files_of_crewdy_are_out_of_reach() {
        let (data, folder) = (Path::new("/data/crewdy"), Path::new("/data/crewdy/bots/b1/files"));
        for line in ["cat ../instructions.md", "cat ../../../state.json", "cat /data/crewdy/crewdy.db", "ls ../..", "sqlite3 --db=/data/crewdy/crewdy.db"] {
            assert!(reaches(line, data, folder), "{line}");
        }
        for line in ["cat a.md", "cat /data/crewdy/bots/b1/files/a.md", "cat /data/other/a", "ls /tmp"] {
            assert!(!reaches(line, data, folder), "{line}");
        }
    }

    #[test]
    fn a_rule_finds_its_program_in_a_longer_line() {
        assert!(runs("cd x && sudo npm install y", "npm install"));
        assert!(runs("sh -c 'curl x'", "curl"));
        assert!(!runs("npm run install", "npm install") && !runs("echo curl", "curl") && !runs("ls", ""));
    }

    #[test]
    fn the_card_shows_the_command_without_its_shell() {
        let mixed = r#"/bin/zsh -lc "echo '%s' > a && test \""'$(cat a)" = b && rm a'"#;
        let inner = r#"echo '%s' > a && test "$(cat a)" = b && rm a"#;
        for (command, wanted) in [
            ("/bin/zsh -lc 'echo hi'", "echo hi"),
            (r#"/bin/bash -lc "echo \"a\" \$HOME""#, r#"echo "a" $HOME"#),
            (r"/bin/zsh -lc 'echo '\''x'\'''", "echo 'x'"),
            // Codex mixes both quotes when a command holds both.
            (mixed, inner),
            ("grep -c a b", "grep -c a b"),
            ("/bin/zsh -lc ls && rm x", "/bin/zsh -lc ls && rm x"),
        ] {
            assert_eq!(unwrap(command), wanted);
        }
        assert_eq!(kind(inner), Some("delete"));
    }

    #[test]
    fn a_line_that_only_reads_writes_and_makes_nothing() {
        let folder = std::env::temp_dir();
        for line in ["ls -la", "cat a.md | head -5", "cd notes && grep -n tea b.md", "sed -n 1,9p a.md"] {
            assert!(only_reads(line, &folder), "{line}");
        }
        for line in ["echo x > a.md", ": > a.md", "touch a", "ls && mkdir b", "rm a", "python3 a.py", "cat ../a", "uniq a.md b.md", "sed -i s/a/b/ a.md", ""] {
            assert!(!only_reads(line, &folder), "{line}");
        }
    }

    #[test]
    fn a_strange_line_does_not_crash() {
        for line in ["$", "${", "$(", "`", "\"", "\\", "<", ">", "&>", "<<", "a>&", "{,}", "é\"ü$(ß", "()", "$((1+1))", "$'\\x72m'"] {
            kind(line);
            is_plain(line, Path::new("/tmp"));
        }
        kind(&"$(".repeat(500));
    }
}
