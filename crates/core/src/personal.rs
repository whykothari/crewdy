//! Finds what names a person in a text: the home folder, email addresses, phone numbers, and the user name. It works on
//! known shapes, so the person still reads a text before it leaves this computer.

use std::ops::Range;

/// How many digits a phone number has. Behind a `+` one less is enough.
const DIGITS: Range<usize> = 9..16;
const LONGEST_GROUP: usize = 8;
/// A shorter user name would hide parts of normal sentences.
const SHORTEST_NAME: usize = 3;

/// Each kind with the mark that takes its place, in the order that Crewdy looks for them.
const KINDS: [(&str, &str); 4] = [("folder", "~"), ("email", "[email]"), ("phone", "[phone]"), ("name", "[name]")];

fn is_mail(word: &str) -> bool {
    word.split_once('@').is_some_and(|(name, host)| {
        let host = host.split('@').next().unwrap_or_default();
        // The end of a version such as `react@18.2.0` is a number.
        let end = host.rsplit_once('.').filter(|(start, _)| !start.is_empty()).map_or("", |(_, end)| end);
        !name.is_empty() && end.chars().count() >= 2 && end.chars().all(char::is_alphabetic)
    })
}

/// The runs of characters that `part` takes.
fn words(text: &str, part: impl Fn(char) -> bool) -> Vec<Range<usize>> {
    let (mut found, mut start) = (Vec::new(), None);
    for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
        match start {
            None if at < text.len() && part(c) => start = Some(at),
            Some(from) if at == text.len() || !part(c) => {
                found.push(from..at);
                start = None;
            }
            _ => {}
        }
    }
    found
}

fn mails(text: &str) -> Vec<Range<usize>> {
    let signs = ['.', '_', '+', '-', '@'];
    words(text, |c| c.is_alphanumeric() || signs.contains(&c))
        .into_iter()
        .map(|word| {
            // The point after a sentence is no part of the address.
            let body = text[word.clone()].trim_end_matches(signs);
            let end = word.start + body.len();
            word.start + body.len() - body.trim_start_matches(signs).len()..end
        })
        .filter(|word| is_mail(&text[word.clone()]))
        .collect()
}

fn names(text: &str, name: &str) -> Vec<Range<usize>> {
    let mut found = words(text, char::is_alphanumeric);
    found.retain(|word| name.len() >= SHORTEST_NAME && text[word.clone()].to_lowercase() == name.to_lowercase());
    found
}

fn folders(text: &str, home: &str) -> Vec<Range<usize>> {
    let alone = |end: usize| !text[end..].starts_with(char::is_alphanumeric);
    let hits = text.match_indices(home).map(|(at, _)| at..at + home.len());
    hits.filter(|hit| home.len() > 1 && alone(hit.end)).collect()
}

/// True when the first three groups are a date, such as 2026-12-30 or 30.12.2026.
fn is_date(groups: &[&str]) -> bool {
    let sizes: Vec<usize> = groups.iter().take(3).map(|group| group.len()).collect();
    let year = |at: usize| groups[at].starts_with("19") || groups[at].starts_with("20");
    (sizes == [4, 2, 2] && year(0)) || (sizes == [2, 2, 4] && year(2))
}

/// The phone numbers in a run of digits and signs.
fn judge(text: &str, start: usize, found: &mut Vec<Range<usize>>) {
    let groups: Vec<&str> = text.split(|c: char| !c.is_ascii_digit()).filter(|group| !group.is_empty()).collect();
    let digits: usize = groups.iter().map(|group| group.len()).sum();
    let place = |part: &str| start + (part.as_ptr() as usize - text.as_ptr() as usize);
    if text.starts_with('+') {
        if (DIGITS.start - 1..DIGITS.end).contains(&digits) {
            found.push(start..start + text.len());
        }
        return;
    }
    if is_date(&groups) {
        if let Some(next) = groups.get(3) {
            judge(&text[place(next) - start..], place(next), found);
        }
        return;
    }
    // More than one number, or decimals in a table.
    if text.contains(' ') && (digits >= DIGITS.end || text.contains('.')) {
        text.split(' ').for_each(|part| judge(part, place(part), found));
        return;
    }
    let address = groups.len() == 4 && text.matches('.').count() == 3 && groups.iter().all(|group| group.parse().is_ok_and(|n: u32| n < 256));
    let decimal = groups.len() == 2 && text.contains('.');
    let sizes = groups.iter().all(|group| group.len() <= LONGEST_GROUP) && groups.iter().skip(1).all(|group| group.len() > 1);
    if groups.len() > 1 && DIGITS.contains(&digits) && sizes && !address && !decimal {
        found.push(start..start + text.len());
    }
}

/// A phone number is a run of digit groups with the usual signs between them.
fn phones(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let digit = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_digit);
    let letter = |at: usize| bytes.get(at).is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
    let opens = |at: usize| digit(at) || (bytes.get(at) == Some(&b'(') && digit(at + 1));
    let (mut found, mut at) = (Vec::new(), 0);
    while at < bytes.len() {
        if !(opens(at) || (bytes[at] == b'+' && opens(at + 1))) {
            // Digits behind a letter are a part of a name or of an ID.
            let word = letter(at);
            at += 1;
            while word && letter(at) {
                at += 1;
            }
            continue;
        }
        let (start, mut ends) = (at, Vec::new());
        at += 1;
        loop {
            while digit(at) {
                at += 1;
            }
            if letter(at) {
                break;
            }
            ends.push(at);
            let signs = bytes[at..].iter().take_while(|b| b" -.()".contains(b)).count();
            if signs == 0 || signs > 3 || !digit(at + signs) || bytes[at..at + signs].windows(2).any(|two| two == b"  ") {
                break;
            }
            at += signs;
        }
        if let Some(end) = ends.last() {
            judge(&text[start..*end], start, &mut found);
        }
        while letter(at) {
            at += 1;
        }
    }
    found
}

/// The same text with a mark for each detail that `wanted` takes. It gets the kind, the exact text, and the mark.
pub fn hide(text: &str, home: &str, mut wanted: impl FnMut(&str, &str, &str) -> bool) -> String {
    let user = home.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut text = text.to_string();
    for (kind, mark) in KINDS {
        let found = match kind {
            "folder" => folders(&text, home),
            "email" => mails(&text),
            "phone" => phones(&text),
            _ => names(&text, user),
        };
        let (mut out, mut last) = (String::new(), 0);
        for place in found {
            if wanted(kind, &text[place.clone()], mark) {
                out += &text[last..place.start];
                out += mark;
                last = place.end;
            }
        }
        text = out + &text[last..];
    }
    text
}

/// The home folder of the person, as `hide` takes it.
pub fn home() -> String {
    std::env::home_dir().unwrap_or_default().display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "/Users/samlee";

    fn found(text: &str) -> Vec<(String, String)> {
        let mut all = Vec::new();
        hide(text, HOME, |kind, text, _| {
            all.push((kind.to_string(), text.to_string()));
            true
        });
        all
    }

    #[test]
    fn phone_numbers_of_many_countries_are_found() {
        for number in [
            "+1 (416) 555-0199", "416-555-0199", "(416) 555-0199", "416.555.0199", "1-800-555-0199", "+14165550199", "+44 7911 123456", "06 12 34 56 78",
            "98765 43210", "0171 12345678", "+4712345678",
        ] {
            assert_eq!(found(&format!("Call {number}, or not.")), [("phone".into(), number.into())], "{number}");
        }
        assert_eq!(found("2026-12-30 416-555-0199"), [("phone".into(), "416-555-0199".into())]);
        assert_eq!(found("416-555-0199 416-555-0100 5b").len(), 2);
    }

    #[test]
    fn other_numbers_stay() {
        for text in [
            "size 1234567890123", "line 12 of 300", "2026-12-30 11:08:00.123456", "30.12.2026 1108", "192.168.100.200", "1234.567890123", "12.5 30.2 14.7 10.1",
            "550e8400-e29b-41d4-a716-446655440000", "1767110880 12", "43.6532 -79.3832", "  120   3400   56000", "react@18.2.0 a @ b, x@y", "1", "+", "(", "é1",
        ] {
            assert!(found(text).is_empty(), "{text}: {:?}", found(text));
        }
    }

    #[test]
    fn a_detail_has_its_exact_text_and_hides_alone() {
        let text = "Mail sam.lee@example.com. See /Users/samlee/a, /Users/samleex/b, SamLee-old, and samlee@example.org";
        let texts: Vec<String> = found(text).into_iter().map(|(_, text)| text).collect();
        assert_eq!(texts, ["/Users/samlee", "sam.lee@example.com", "samlee@example.org", "SamLee"]);
        assert_eq!(
            hide(text, HOME, |kind, _, _| kind == "folder" || kind == "name"),
            "Mail sam.lee@example.com. See ~/a, /Users/samleex/b, [name]-old, and [name]@example.org"
        );
        assert_eq!(hide(text, "/", |_, _, _| true).matches("[email]").count(), 2);
    }
}
