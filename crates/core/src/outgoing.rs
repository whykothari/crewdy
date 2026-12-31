//! Warns before a message leaves with private data in it, such as a card number. It works on known shapes. So it is a
//! warning for the person on the approval card, and no promise to find every leak.

use crate::redact::redact;
use std::path::Path;

const DOT: char = '•';
const CARD: std::ops::RangeInclusive<usize> = 13..=19;
const SSN: [usize; 3] = [3, 2, 4];
const SECRET_WORDS: [&str; 4] = ["password", "passcode", "pin code", "security code"];
const HEALTH_WORDS: [&str; 10] = [
    "diagnosis", "diagnosed", "prescription", "medication", "therapy", "hiv", "cancer", "pregnant", "depression", "blood test",
];
/// A longer attachment is not a note or a form.
const FILE_LIMIT: u64 = 2 * 1024 * 1024;

/// The check digit of a card number, by Luhn. One of ten other long numbers has a right one too, such as a time in
/// milliseconds or the name of a folder. So the first digit of a short one, and the groups, must also fit a card.
fn is_card(digits: &[u8], groups: &[usize]) -> bool {
    let is_time = digits.len() == 13 && digits[0] == 1;
    let fits = groups.len() == 1 || groups.iter().all(|group| *group <= 6) || groups == [6, 13];
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(at, digit)| {
            let digit = u32::from(*digit) * if at % 2 == 1 { 2 } else { 1 };
            if digit > 9 { digit - 9 } else { digit }
        })
        .sum();
    CARD.contains(&digits.len()) && !is_time && fits && sum.is_multiple_of(10) && digits.iter().any(|digit| *digit != digits[0])
}

/// Runs of digits, with single spaces or hyphens between them: the byte range, the digits, and the group sizes.
fn numbers(text: &str) -> Vec<(std::ops::Range<usize>, Vec<u8>, Vec<usize>)> {
    let bytes = text.as_bytes();
    let (mut found, mut at) = (Vec::new(), 0);
    while at < bytes.len() {
        if !bytes[at].is_ascii_digit() || (at > 0 && bytes[at - 1].is_ascii_alphanumeric()) {
            at += 1;
            continue;
        }
        let (start, mut digits, mut groups) = (at, Vec::new(), vec![0]);
        while at < bytes.len() {
            if bytes[at].is_ascii_digit() {
                digits.push(bytes[at] - b'0');
                *groups.last_mut().expect("groups has one entry") += 1;
            } else if b" -".contains(&bytes[at]) && bytes.get(at + 1).is_some_and(u8::is_ascii_digit) {
                groups.push(0);
            } else {
                break;
            }
            at += 1;
        }
        found.push((start..at, digits, groups));
    }
    found
}

fn has_word(text: &str, word: &str) -> bool {
    let edge = |c: Option<char>| !c.is_some_and(char::is_alphanumeric);
    text.match_indices(word).any(|(at, _)| edge(text[..at].chars().next_back()) && edge(text[at + word.len()..].chars().next()))
}

/// What a text has that should not leave by mistake.
fn check(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (_, digits, groups) in numbers(text) {
        if is_card(&digits, &groups) {
            let last: String = digits[digits.len() - 4..].iter().map(ToString::to_string).collect();
            found.push(format!("Card number that ends in {last}"));
        } else if groups == SSN {
            found.push("Government ID number".into());
        }
    }
    let lower = text.to_lowercase();
    if let Some(word) = SECRET_WORDS.iter().find(|word| has_word(&lower, word)) {
        found.push(format!("The word \"{word}\""));
    }
    if let Some(word) = HEALTH_WORDS.iter().find(|word| has_word(&lower, word)) {
        found.push(format!("A health detail (\"{word}\")"));
    }
    found.dedup();
    found
}

/// The files that a message names, when they are text that Crewdy can read.
fn attachments(text: &str, folder: &Path) -> Vec<(String, String)> {
    let words = text.split([' ', '\n', '"', '\'', '=', ',', ';', '(', ')', '<', '>']).map(|word| word.trim_start_matches('@'));
    let mut files: Vec<(String, String)> = words
        .filter(|word| word.contains(['.', '/']) && word.len() > 2)
        .filter_map(|word| {
            let path = folder.join(word);
            let small = path.metadata().is_ok_and(|file| file.is_file() && file.len() <= FILE_LIMIT);
            let bytes = small.then(|| std::fs::read(&path).ok())??;
            Some((path.file_name()?.to_string_lossy().into_owned(), String::from_utf8_lossy(&bytes).into_owned()))
        })
        .collect();
    files.dedup();
    files
}

/// True for a text with private data or a key in it.
pub fn is_private(text: &str) -> bool {
    !check(text).is_empty() || redact(text) != text
}

/// The warnings for a message and for the files that it names.
pub fn warnings(text: &str, folder: &Path) -> Vec<String> {
    let mut all = check(text);
    for (name, body) in attachments(text, folder) {
        all.extend(check(&body).into_iter().map(|found| format!("{found}, in {name}")));
    }
    all
}

/// The text with each card number and ID number hidden, except the last 4 digits.
pub fn mask(text: &str) -> String {
    let mut out = text.to_string();
    for (range, digits, groups) in numbers(text).into_iter().rev() {
        if !is_card(&digits, &groups) && groups != SSN {
            continue;
        }
        let mut left = digits.len();
        let hidden: String = text[range.clone()]
            .chars()
            .map(|c| {
                if !c.is_ascii_digit() {
                    return c;
                }
                left -= 1;
                if left < 4 { c } else { DOT }
            })
            .collect();
        out.replace_range(range, &hidden);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_number_warns_and_is_masked() {
        let text = "Hi Sam, use 4111 1111 1111 1111 please";
        assert_eq!(check(text), ["Card number that ends in 1111"]);
        assert_eq!(mask(text), "Hi Sam, use •••• •••• •••• 1111 please");
        assert_eq!(mask("3782-822463-10005 or 4222222222222"), "••••-••••••-•0005 or •••••••••2222");
        assert_eq!(mask("SSN 078-05-1120"), "SSN •••-••-1120");
        for fine in ["Call 555 123 4567", "Order 4111111111111112", "Meet at 10:30 on 2026-12-30", "0000 0000 0000 0000", "at 1798698398920", "/tmp/crewdy-test-4111-1111111114/files"] {
            assert!(check(fine).is_empty(), "{fine}");
            assert_eq!(mask(fine), fine);
        }
    }

    #[test]
    fn words_count_only_as_whole_words() {
        assert_eq!(check("My password is on the desk").len(), 1);
        assert!(check("Her diagnosis came")[0].contains("diagnosis"));
        assert!(check("I archived the scancer file").is_empty());
    }

    #[test]
    fn an_attachment_is_checked_too() {
        let folder = std::env::temp_dir().join(format!("crewdy-outgoing-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("form.txt"), "Card: 4111-1111-1111-1111").unwrap();
        assert_eq!(warnings("mail -a form.txt sam@example.com", &folder), ["Card number that ends in 1111, in form.txt"]);
        assert!(warnings("mail -a none.txt sam@example.com", &folder).is_empty());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
