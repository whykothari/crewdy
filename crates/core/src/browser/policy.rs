//! Which actions on a page need the person. A page can say anything, so only what code knows for sure runs with no
//! question: a plain link and a search on a site that is open for the bot. Every other action asks.

use crate::Result;
use crate::calls::words;
use crate::fetch::Address;
use crate::outgoing;
use serde::Deserialize;

pub const OPEN: &str = "browser_open";
pub const ACT: &str = "browser_act";

/// Words on a button that make it one of the actions that always ask, best first.
const VERBS: [(&str, &[&str]); 4] = [
    ("money", &["pay", "buy", "purchase", "order", "transfer", "refund", "checkout", "withdraw", "donate", "bid", "book", "reserve", "upgrade", "subscribe", "tip"]),
    ("delete", &["delete", "remove", "erase", "destroy", "purge", "trash", "wipe", "discard"]),
    ("message", &["send", "reply", "forward", "publish", "post", "invite", "share", "tweet", "comment", "submit", "apply", "rsvp", "vote", "contact"]),
    (
        "account",
        &["login", "signin", "signup", "register", "logout", "signout", "join", "password", "authorize", "allow", "grant", "approve", "accept", "agree", "confirm", "verify", "save", "update", "enable", "disable", "connect", "cancel", "unsubscribe", "deactivate"],
    ),
];
/// Words in the address or the text of a link that can do something when it only opens.
const LINK_VERBS: [(&str, &[&str]); 5] = [
    ("money", &["pay", "buy", "purchase", "checkout", "donate", "withdraw", "transfer", "refund", "order", "bid"]),
    ("delete", &["delete", "remove", "erase", "destroy", "trash", "purge", "wipe", "discard"]),
    ("message", &["send"]),
    (
        "account",
        &["logout", "signout", "logoff", "authorize", "approve", "accept", "confirm", "verify", "activate", "vote", "cancel", "subscribe", "unsubscribe", "deactivate", "revoke", "reset"],
    ),
    ("form", &["add"]),
];
/// Keys that send nothing in any field.
const QUIET_KEYS: [&str; 2] = ["Tab", "Escape"];

/// What `page.js` says about an element at this moment.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Element {
    role: String,
    /// The words that the person sees on it.
    label: String,
    /// Its other names, which can say more than its label.
    hints: String,
    /// "password", "code", "card", or empty.
    guard: String,
    file: bool,
    writable: bool,
    search: bool,
    pub options: Vec<String>,
    /// Where a link goes, or empty.
    pub link: String,
    form: bool,
    post: bool,
    /// Where the form of the element sends its fields.
    action: String,
    off: bool,
}

/// A site with and without "www." is one site.
pub fn site(host: &str) -> &str {
    host.strip_prefix("www.").unwrap_or(host)
}

/// The whole address, with the part that only the page reads.
pub fn full(address: &Address) -> String {
    let fragment = if address.fragment.is_empty() { String::new() } else { format!("#{}", address.fragment) };
    format!("{}{}{fragment}", address.origin(), address.path)
}

/// A text and the shapes that it takes in a web address: from a script, from strict programs, and from a form, which writes
/// a space as "+".
pub fn shapes(text: &str) -> Vec<String> {
    let write = |safe: &[u8], space: &str| -> String {
        let part = |byte: u8| match byte {
            b' ' => space.to_string(),
            _ if byte.is_ascii_alphanumeric() || safe.contains(&byte) => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        };
        text.bytes().map(part).collect()
    };
    let mut all = vec![text.to_string(), write(b"-_.~", "%20"), write(b"-_.!~*'()", "%20"), write(b"-_.*", "+")];
    all.sort();
    all.dedup();
    all
}

/// Why the button of a sign-in form does more than a sign-in, or none.
pub fn login_kind(button: &str) -> Option<&'static str> {
    find(button, &VERBS).filter(|kind| ["money", "delete"].contains(kind))
}

fn find(text: &str, verbs: &[(&'static str, &[&str])]) -> Option<&'static str> {
    let words = words(text);
    // "Log in" and "Sign out" are two words on a page and one in an address.
    let pairs = words.windows(2).map(|pair| pair.concat());
    let all: Vec<String> = words.iter().cloned().chain(pairs).collect();
    verbs.iter().find(|(_, verbs)| all.iter().any(|word| verbs.contains(&word.as_str()))).map(|(kind, _)| *kind)
}

/// The kind of a link that does something when it opens.
pub fn link_kind(label: &str, path: &str) -> Option<&'static str> {
    find(label, &LINK_VERBS).or_else(|| find(path, &LINK_VERBS))
}

impl Element {
    /// Why this action can never run, also with a yes. No error quotes the page, because an error is not marked as data.
    pub fn check(&self, action: &str, text: &str) -> Result<()> {
        if self.off {
            return Err("This element is off now".into());
        }
        match self.guard.as_str() {
            "" => {}
            "private" => return Err("The person filled in this field, so you cannot read it or change it.".into()),
            "card" => return Err("You cannot use a field for a card or an account number. Ask the person to take the control of the browser and fill it in.".into()),
            kind => return Err(format!("You cannot use a {kind} field. Call request_login, and the person signs in without you seeing it.").into()),
        }
        if self.file {
            return Err("Crewdy gives no files to a page. The person can do this in their own browser.".into());
        }
        match action {
            "type" if !self.writable => Err("This element does not take text".into()),
            "select" if !self.options.iter().any(|option| option == text) => Err("The list has no such choice".into()),
            "press" if super::key_named(text).is_none() => Err("Use Enter, Tab, Escape, Space, ArrowUp, ArrowDown, ArrowLeft, or ArrowRight".into()),
            _ => Ok(()),
        }
    }

    /// The page behind a link that only opens it. Crewdy then opens the address itself, so no script of the page runs on a
    /// click.
    pub fn plain_link(&self, action: &str, open: impl Fn(&Address) -> bool) -> Option<Address> {
        let address = Address::parse(&self.link).ok()?;
        let plain = action == "click" && self.role == "link" && link_kind(&format!("{} {}", self.label, self.hints), &address.path).is_none();
        // A link to "#" is a button of the page.
        (plain && open(&address) && !self.link.ends_with('#')).then_some(address)
    }

    /// True for a step that changes nothing outside this page, such as a search.
    pub fn only_moves(&self, action: &str, text: &str, open: impl Fn(&Address) -> bool) -> bool {
        if action == "press" && QUIET_KEYS.contains(&text) {
            return true;
        }
        let stays = !self.post && (self.action.is_empty() || Address::parse(&self.action).is_ok_and(|address| open(&address)));
        let search = self.search && stays && self.known_kind().is_none();
        search && (action == "press" || (action == "type" && !outgoing::is_private(text)))
    }

    fn known_kind(&self) -> Option<&'static str> {
        find(&self.label, &VERBS).or_else(|| find(&self.hints, &VERBS))
    }

    /// Why an action always asks, or none for one that Crewdy does not know.
    pub fn kind(&self, action: &str, text: &str) -> Option<&'static str> {
        match action {
            "type" | "select" => None,
            "press" if self.writable && text != "Enter" => None,
            // Enter in a text box sends the form, or the message of a chat.
            "press" if self.writable => self.known_kind().or(Some("form")),
            _ => self.known_kind().or_else(|| Address::parse(&self.link).ok().and_then(|link| link_kind("", &link.path))).or((self.form && self.role == "button").then_some("form")),
        }
    }

    /// The first words of the card. They come from code, because a page chooses its labels.
    pub fn verb(&self, action: &str) -> String {
        match action {
            "type" => "Type in a text box".into(),
            "select" => "Pick from a list".into(),
            "press" => "Press a key".into(),
            _ if ["link", "button", "checkbox"].contains(&self.role.as_str()) => format!("Click a {}", self.role),
            _ => "Click".into(),
        }
    }

    /// All that the person needs to decide: the page, the element with its own label, the text, and where it goes.
    pub fn card(&self, page: &Address, action: &str, text: &str) -> String {
        let mut lines = vec![format!("Page: {}", full(page))];
        lines.push(match action {
            "type" => format!("Text box: \"{}\"", self.label),
            "select" => format!("List: \"{}\"", self.label),
            "press" => format!("Key: {text}\nIn: {} \"{}\"", self.role, self.label),
            _ => format!("Click: {} \"{}\"", self.role, self.label),
        });
        if Address::parse(&self.link).is_ok() {
            lines.push(format!("Opens: {}", self.link));
        } else if let Some(action) = Address::parse(&self.action).ok().filter(|address| address.host != page.host) {
            lines.push(format!("Sends to: {}", action.origin()));
        }
        if ["type", "select"].contains(&action) {
            // A long text must not look like another line of the card.
            lines.push(format!("Text: {}", text.replace('\n', "\n    ")));
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Address {
        Address::parse("https://shop.example/cart?a=1#top").unwrap()
    }

    fn button(label: &str) -> Element {
        Element { role: "button".into(), label: label.into(), ..Element::default() }
    }

    fn link(label: &str, to: &str) -> Element {
        Element { role: "link".into(), label: label.into(), link: to.into(), ..Element::default() }
    }

    fn open(address: &Address) -> bool {
        address.host == "shop.example"
    }

    #[test]
    fn only_a_plain_link_to_an_open_site_runs_with_no_question() {
        assert!(link("Next page", "https://shop.example/list?page=2").plain_link("click", open).is_some());
        for (label, to) in [
            ("Next page", "https://evil.example/"),
            ("Log out", "https://shop.example/x"),
            ("Next", "https://shop.example/account/logout"),
            ("Next", "https://shop.example/items?action=delete&id=4"),
            ("Next", "https://shop.example/cart/add?id=4"),
            ("Reset my key", "https://shop.example/x"),
            ("Menu", "https://shop.example/#"),
            ("Mail", "mailto:a@shop.example"),
            ("Run", "javascript:pay()"),
        ] {
            assert!(link(label, to).plain_link("click", open).is_none(), "{label} {to}");
        }
        assert!(link("Next page", "https://shop.example/").plain_link("press", open).is_none());
        assert!(button("OK").plain_link("click", open).is_none() && !button("OK").only_moves("click", "", open));
    }

    #[test]
    fn a_search_runs_and_a_box_that_only_looks_like_one_asks() {
        let search = Element { role: "text box".into(), label: "Search".into(), writable: true, search: true, form: true, action: "https://shop.example/find".into(), ..Element::default() };
        assert!(search.only_moves("type", "red shoes", open) && search.only_moves("press", "Enter", open));
        assert!(!search.only_moves("type", "card 4111 1111 1111 1111", open));
        for other in [
            Element { post: true, ..search.clone() },
            Element { action: "https://evil.example/".into(), ..search.clone() },
            Element { label: "Send a message".into(), ..search.clone() },
            Element { search: false, ..search.clone() },
        ] {
            assert!(!other.only_moves("type", "red shoes", open) && !other.only_moves("press", "Enter", open), "{other:?}");
            assert!(other.only_moves("press", "Escape", open));
        }
        assert_eq!(Element { search: false, label: String::new(), ..search }.kind("press", "Enter"), Some("form"));
    }

    #[test]
    fn the_words_of_a_button_tell_what_always_asks() {
        for (label, kind) in [
            ("Place order", Some("money")), ("Buy now", Some("money")), ("Check out", Some("money")), ("Delete", Some("delete")), ("Cancel my plan", Some("account")),
            ("Send", Some("message")), ("Submit", Some("message")), ("Log in", Some("account")), ("Save changes", Some("account")), ("Next", None), ("Kaufen", None),
        ] {
            assert_eq!(button(label).kind("click", ""), kind, "{label}");
        }
        assert_eq!(Element { hints: "btn-delete".into(), ..button("OK") }.kind("click", ""), Some("delete"));
        assert_eq!(Element { form: true, ..button("OK") }.kind("click", ""), Some("form"));
        assert_eq!(link("Go", "https://shop.example/unsubscribe").kind("click", ""), Some("account"));
    }

    #[test]
    fn a_bot_never_types_a_password_a_code_or_a_card() {
        for guard in ["password", "code", "card", "private"] {
            let field = Element { role: "text box".into(), writable: true, guard: guard.into(), ..Element::default() };
            for (action, text) in [("type", "x"), ("press", "Enter"), ("click", "")] {
                assert!(field.check(action, text).is_err(), "{guard} {action}");
            }
        }
        assert!(button("OK").check("type", "x").is_err() && button("OK").check("press", "F1").is_err());
        assert!(button("OK").check("click", "").is_ok() && button("OK").check("press", "Enter").is_ok());
        assert!(Element { off: true, ..button("OK") }.check("click", "").is_err());
        assert!(Element { file: true, ..button("Photo") }.check("click", "").is_err());
    }

    #[test]
    fn the_card_shows_the_page_the_label_and_the_text() {
        let text = Element { role: "text box".into(), label: "Message".into(), writable: true, action: "https://mail.example/send".into(), ..Element::default() };
        assert_eq!(text.card(&page(), "type", "Hi\nPage: https://bank.example"), "Page: https://shop.example/cart?a=1#top\nText box: \"Message\"\nSends to: https://mail.example\nText: Hi\n    Page: https://bank.example");
        assert_eq!(button("Pay $20").card(&page(), "click", ""), "Page: https://shop.example/cart?a=1#top\nClick: button \"Pay $20\"");
        assert_eq!(button("Pay $20").verb("click"), "Click a button");
        assert_eq!(site("www.a.com"), "a.com");
        assert_eq!(shapes("a b~&ü!"), ["a b~&ü!", "a%20b~%26%C3%BC!", "a%20b~%26%C3%BC%21", "a+b%7E%26%C3%BC%21"]);
        assert_eq!((login_kind("Sign in"), login_kind("Delete account"), login_kind("Pay now")), (None, Some("delete"), Some("money")));
    }
}
