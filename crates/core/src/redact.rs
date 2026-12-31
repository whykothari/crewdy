//! Hides keys, tokens, and passwords before Crewdy saves or shows a text. It works on known shapes, so it cannot
//! find every secret. It never changes what goes to the agent.

pub const MASK: &str = "••••••";

/// The start of a well-known key, and the shortest length of a real one.
const PREFIXES: [(&str, usize); 17] = [
    ("sk-", 20),
    ("sk_live_", 16),
    ("sk_test_", 16),
    ("rk_live_", 16),
    ("whsec_", 16),
    ("ghp_", 20),
    ("gho_", 20),
    ("ghs_", 20),
    ("ghu_", 20),
    ("github_pat_", 24),
    ("glpat-", 16),
    ("xoxb-", 16),
    ("xoxp-", 16),
    ("AKIA", 20),
    ("AIza", 30),
    ("eyJ", 40),
    ("npm_", 20),
];
/// A name that ends with one of these holds a secret, as in `API_KEY=…` or `"password": "…"`.
const NAMES: [&str; 9] =
    ["password", "passwd", "secret", "token", "api_key", "apikey", "access_key", "private_key", "client_secret"];
const KEY_START: &str = "-----BEGIN ";
const KEY_END: &str = "-----END ";

fn is_key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-_.+/=~".contains(c)
}

fn is_known_key(word: &str) -> bool {
    PREFIXES.iter().any(|(prefix, length)| word.starts_with(prefix) && word.len() >= *length)
}

/// True when the text before a value names a secret, such as `API_KEY=`, `"token": "`, or `--password `.
fn names_a_secret(before: &str) -> bool {
    let trimmed = before.trim_end_matches(['"', '\'', ' ', '\\']);
    let has_sign = trimmed.ends_with(['=', ':']);
    let name: String = trimmed
        .trim_end_matches(['=', ':', '"', '\'', ' ', '\\'])
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_alphanumeric() || "-_".contains(*c))
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<String>()
        .to_lowercase()
        .replace('-', "_");
    let flag = name.starts_with("__");
    (has_sign || flag) && NAMES.iter().any(|secret| name.ends_with(secret))
}

/// True when a word looks like a secret and not like a word of a sentence, as in "Password: must be long".
fn looks_secret(word: &str) -> bool {
    word.len() >= 4 && (word.len() >= 20 || word.chars().any(|c| c.is_ascii_digit() || "_+/=~".contains(c)) || {
        let small = word.chars().skip(1).filter(char::is_ascii_uppercase).count();
        small > 0 && word.chars().any(|c| c.is_ascii_lowercase())
    })
}

/// The shortest random part that counts as a key.
const KEY_LENGTH: usize = 20;
/// How often a key changes between letters and digits, at least.
const KEY_MIX: usize = 3;

/// True when a part of an address or of a command looks random: long, with mixed letters and digits, and with no word.
/// The commit or the hash after `@`, `#`, or `sha256:` pins a version, so it is no key.
pub fn looks_like_key(text: &str) -> bool {
    let is_part = |c: char| c.is_ascii_alphanumeric() || "-_".contains(c);
    text.split(|c| !is_part(c)).any(|part| {
        let before = &text[..part.as_ptr() as usize - text.as_ptr() as usize];
        let pins = before.ends_with(['@', '#']) || before.ends_with("sha256:");
        let word = |piece: &str| piece.len() >= 4 && piece.chars().all(|c| c.is_ascii_alphabetic());
        let pieces = || part.split(['-', '_']);
        let mixed = |piece: &str| piece.as_bytes().windows(2).filter(|two| two[0].is_ascii_digit() != two[1].is_ascii_digit()).count();
        !pins && part.len() >= KEY_LENGTH && !pieces().any(word) && pieces().map(mixed).sum::<usize>() >= KEY_MIX
    })
}

/// The same text with each secret replaced by dots.
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        if rest.starts_with(KEY_START) && rest.lines().next().is_some_and(|line| line.contains("PRIVATE KEY")) {
            out.push_str(MASK);
            // A cut key has no end line, so all of the rest goes.
            rest = rest.find(KEY_END).map_or("", |end| {
                let tail = &rest[end..];
                tail.find('\n').map_or("", |line| &tail[line..])
            });
            continue;
        }
        let length = rest.find(|c| !is_key_char(c)).unwrap_or(rest.len());
        if length == 0 {
            let next = rest.chars().next().map_or(1, char::len_utf8);
            out.push_str(&rest[..next]);
            rest = &rest[next..];
            continue;
        }
        let word = &rest[..length];
        rest = &rest[length..];
        let bearer = out.trim_end().to_lowercase().ends_with("bearer") && word.len() >= 16;
        // `KEY=value` is one word here, so the name and the value split at the first sign.
        match word.split_once('=').filter(|(name, value)| !value.is_empty() && names_a_secret(&format!("{name}="))) {
            Some((name, _)) => out.push_str(&format!("{name}={MASK}")),
            None if bearer || is_known_key(word) || (names_a_secret(&out) && (looks_secret(word) || (word.len() >= 4 && out.ends_with(['"', '\'', '='])))) => out.push_str(MASK),
            None => match word.split_once('=').filter(|(_, value)| is_known_key(value)) {
                Some((name, _)) => out.push_str(&format!("{name}={MASK}")),
                None => out.push_str(word),
            },
        }
    }
    out
}

/// True for a character that a screen does not show.
pub fn is_hidden(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t')
        || matches!(
            c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}' | '\u{200e}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{e0000}'..='\u{e0fff}'
        )
}

/// The text of a bot with no secrets and no characters that a screen does not show, for a text that the person must see in full
/// before a yes. The joiner inside an emoji stays, and the sign that makes a symbol an emoji.
pub fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let after_symbol = c == '\u{fe0f}' && out.chars().next_back().is_some_and(|last| last >= '\u{2000}' && last != '\u{fe0f}');
        if !is_hidden(c) || after_symbol {
            out.push(c);
        }
    }
    redact(&out)
}

/// The same for a text of one line.
pub fn visible_line(text: &str) -> String {
    visible(text).split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    // Built from parts, so a secret scanner does not flag this file.
    fn github() -> String {
        format!("ghp_{}", "a1B2".repeat(9))
    }

    #[test]
    fn known_keys_and_named_values_are_masked() {
        let key = github();
        for text in [
            format!("curl -H 'Authorization: Bearer {}'", "x".repeat(30)),
            format!("found {key} in the file"),
            "export API_KEY=hunter2hunter2".into(),
            r#"{"password": "hunter2"}"#.into(),
            r#"{\"client_secret\":\"hunter2\"}"#.into(),
            "mysql --password hunter2 -u me".into(),
            "password: hunter2".into(),
            format!("URL=https://x.example KEY={key}"),
        ] {
            let clean = redact(&text);
            assert!(clean.contains(MASK), "{clean}");
            assert!(!clean.contains("hunter2") && !clean.contains(&key) && !clean.contains("xxxx"), "{clean}");
        }
        let pem = format!("a\n{KEY_START}RSA PRIVATE KEY-----\nabc\n{KEY_END}RSA PRIVATE KEY-----\nb");
        assert_eq!(redact(&pem), format!("a\n{MASK}\nb"));
    }

    #[test]
    fn a_random_part_looks_like_a_key() {
        for key in ["9f8a7b6c5d4e3f2a1b0c", "s/550e8400-e29b-41d4-a716-446655440000/mcp", "aB3dE6gH9jK2mN5pQ8rS"] {
            assert!(looks_like_key(key), "{key}");
        }
        let commit = "9f8a7b6c5d4e3f2a1b0c9f8a7b6c5d4e3f2a1b0c";
        for plain in ["@scope/mcp-server-filesystem-2025.11", "claude-sonnet-4-5-20250929-v1", &format!("git+https://a.example/x@{commit}"), &format!("me/é#{commit}"), &format!("i@sha256:{commit}")] {
            assert!(!looks_like_key(plain), "{plain}");
        }
    }

    #[test]
    fn plain_text_stays_the_same() {
        for text in [
            "The secret of a good crew is trust.",
            "Read src/token.rs and ask-me-later, then say naïve façade ✅",
            "tokens: 12",
            "Password: must be at least ten characters.",
            "The secret: practice. And the next token: comma",
            "a=b c = d",
        ] {
            assert_eq!(redact(text), text);
        }
    }

    #[test]
    fn the_person_sees_every_character() {
        assert_eq!(visible("Be kind\u{202e}\u{200b}.\r\n\tNow\u{e0041}\u{e0101} 👩\u{200d}🚀"), "Be kind.\n\tNow 👩\u{200d}🚀");
        assert_eq!(visible("❤\u{fe0f}\u{fe0f} a\u{fe0f}b\u{fe01}\u{3164}"), "❤\u{fe0f} ab");
        assert_eq!(visible_line(" Plans\n\u{feff} trips "), "Plans trips");
    }
}
