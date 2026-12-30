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
}
