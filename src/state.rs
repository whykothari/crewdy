use crate::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const WEEK_SECONDS: u64 = 7 * 24 * 60 * 60;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub name: String,
    pub threshold: f32,
}

const NAME_LENGTH: std::ops::RangeInclusive<usize> = 2..=20;

/// One assistant on one host platform.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bot {
    /// Never changes, so the bridge keeps its connection after a rename.
    pub id: String,
    /// The host product, such as Dot or Grok Bot.
    pub service: String,
    /// The name on the host platform.
    pub name: String,
    /// The time of the last host picture change. The picture is host-icons/<id>.
    #[serde(default)]
    pub icon: Option<u64>,
    /// The name set in Crewdy. It replaces the host name in Crewdy and as the wake word.
    #[serde(default)]
    pub alias_name: Option<String>,
    /// The time of the last alias icon change. The icon is alias-icons/<id>.png.
    #[serde(default)]
    pub alias_icon: Option<u64>,
    /// The voice that reads the replies. None is the system voice.
    #[serde(default)]
    pub voice: Option<String>,
    /// The reading speed. None is 1.0.
    #[serde(default)]
    pub speed: Option<f32>,
    /// Pinned bots sit at the top of the sidebar, under the primary bot.
    #[serde(default)]
    pub pinned: bool,
    /// A hidden bot leaves the sidebar but keeps its wake word. A new message brings it back.
    #[serde(default)]
    pub hidden: bool,
    /// A reply came while the person was not on this bot's page.
    #[serde(default)]
    pub unread: bool,
}

impl Bot {
    pub fn new(id: &str, service: &str, name: &str) -> Self {
        Self {
            id: id.into(),
            service: service.into(),
            name: name.into(),
            icon: None,
            alias_name: None,
            alias_icon: None,
            voice: None,
            speed: None,
            pinned: false,
            hidden: false,
            unread: false,
        }
    }

    /// The alias name if there is one, else the host name.
    pub fn shown_name(&self) -> &str {
        self.alias_name.as_deref().unwrap_or(&self.name)
    }

    pub fn word(&self) -> String {
        self.shown_name().trim().to_uppercase()
    }
}

#[derive(Default, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub bots: Vec<Bot>,
    pub words: Vec<Word>,
    pub voice: Vec<f32>,
    pub sent: Vec<u64>,
    /// The assistant page that the window showed last.
    #[serde(default)]
    pub page: Option<String>,
    /// The main bot: first in the sidebar, the page Crewdy opens at start, and the bot of Talk to Primary Bot.
    #[serde(default)]
    pub primary: Option<String>,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |t| t.as_secs())
}

impl State {
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn bot(&self, id: &str) -> Option<&Bot> {
        self.bots.iter().find(|bot| bot.id == id)
    }

    /// Removes a bot and the wake word that only it used.
    pub fn remove_bot(&mut self, id: &str) -> Result<Bot> {
        let index = self
            .bots
            .iter()
            .position(|bot| bot.id == id)
            .ok_or_else(|| format!("no bot {id}"))?;
        let bot = self.bots.remove(index);
        let word = bot.word();
        if !self.bots.iter().any(|other| other.word() == word) {
            self.words.retain(|w| w.name != word);
        }
        if self.primary.as_deref() == Some(id) {
            self.primary = None;
        }
        if self.page.as_deref() == Some(id) {
            self.page = None;
        }
        Ok(bot)
    }

    /// The order of the sidebar: the primary bot, then pinned bots, then the others, each group in the order added.
    pub fn sidebar_order(&self) -> Vec<&Bot> {
        let rank = |bot: &Bot| {
            if self.primary.as_deref() == Some(bot.id.as_str()) {
                0
            } else if bot.pinned {
                1
            } else {
                2
            }
        };
        let mut bots: Vec<&Bot> = self.bots.iter().collect();
        bots.sort_by_key(|bot| rank(bot));
        bots
    }

    pub fn bot_mut(&mut self, id: &str) -> Result<&mut Bot> {
        self.bots
            .iter_mut()
            .find(|bot| bot.id == id)
            .ok_or_else(|| format!("no bot {id}").into())
    }

    /// The bot that a heard wake word belongs to.
    pub fn bot_for_word(&self, word: &str) -> Option<&Bot> {
        self.bots.iter().find(|bot| bot.word() == word)
    }

    /// Cleans a new name for a bot, or says why it cannot be a wake word.
    pub fn check_name(&self, id: &str, name: &str) -> Result<String> {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if !NAME_LENGTH.contains(&name.chars().count()) {
            return Err(format!(
                "Use {} to {} letters",
                NAME_LENGTH.start(),
                NAME_LENGTH.end()
            )
            .into());
        }
        // The speech model knows English letters only.
        if !name.chars().all(|c| c.is_ascii_alphabetic() || c == ' ') {
            return Err("Use English letters and spaces only".into());
        }
        let word = name.to_uppercase();
        if let Some(other) = self
            .bots
            .iter()
            .find(|bot| bot.id != id && bot.word() == word)
        {
            return Err(format!("{} already uses this name", other.service).into());
        }
        Ok(name)
    }

    /// Gives a bot a new alias name and the wake word that was trained for it.
    /// The host name clears the alias, because the host is not changed.
    pub fn rename(&mut self, id: &str, name: &str, word: Word, voice: Vec<f32>) -> Result<()> {
        let bot = self.bot_mut(id)?;
        let old = bot.word();
        bot.alias_name = (!name.eq_ignore_ascii_case(&bot.name)).then(|| name.into());
        self.words.retain(|w| w.name != old);
        self.add_word(word, voice);
        Ok(())
    }

    /// Takes a new name from the host. Without an alias, the old wake word stops, so it must be taught again.
    pub fn set_host_name(&mut self, id: &str, name: &str) -> Result<()> {
        let bot = self.bot_mut(id)?;
        if bot.name == name {
            return Ok(());
        }
        let old = bot.word();
        bot.name = name.into();
        if bot.alias_name.is_none() {
            self.words.retain(|w| w.name != old);
        }
        Ok(())
    }

    /// Renames into place, because the menu bar app and the add command share this file.
    pub fn save(&self, path: &Path) -> Result<()> {
        let temp = path.with_extension("tmp");
        std::fs::write(&temp, serde_json::to_vec(self)?)?;
        Ok(std::fs::rename(temp, path)?)
    }

    pub fn add_word(&mut self, word: Word, voice: Vec<f32>) {
        self.words.retain(|old| old.name != word.name);
        self.words.push(word);
        self.voice = if self.voice.len() == voice.len() {
            self.voice
                .iter()
                .zip(&voice)
                .map(|(a, b)| (a + b) / 2.0)
                .collect()
        } else {
            voice
        };
    }

    pub fn record_send(&mut self) -> usize {
        let cutoff = now().saturating_sub(WEEK_SECONDS);
        self.sent.retain(|time| *time >= cutoff);
        self.sent.push(now());
        self.sent.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{DOT, GROK};

    fn word(name: &str) -> Word {
        Word {
            name: name.into(),
            threshold: 0.2,
        }
    }

    #[test]
    fn a_new_or_old_file_starts_with_no_bots() {
        let dir = std::env::temp_dir().join(format!("crewdy-state-{}", now()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");
        assert!(State::load(&path).unwrap().bots.is_empty());
        std::fs::write(&path, r#"{"words":[],"voice":[],"sent":[]}"#).unwrap();
        assert!(State::load(&path).unwrap().bots.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn with(bots: Vec<Bot>) -> State {
        State {
            bots,
            ..State::default()
        }
    }

    #[test]
    fn a_name_must_be_a_new_english_word() {
        let state = with(vec![
            Bot::new(DOT, "Dot", "Nova"),
            Bot::new(GROK, "Grok Bot", "Grok"),
        ]);
        assert_eq!(
            state.check_name(DOT, "  Miss   Nova ").unwrap(),
            "Miss Nova"
        );
        assert_eq!(state.check_name(DOT, "nova").unwrap(), "nova");
        assert!(
            state
                .check_name(DOT, "grok")
                .unwrap_err()
                .to_string()
                .contains("Grok Bot")
        );
        assert!(state.check_name(DOT, "N").is_err());
        assert!(state.check_name(DOT, "Nova2").is_err());
        assert!(state.check_name(DOT, "Zoë").is_err());
    }

    #[test]
    fn a_rename_moves_the_wake_word_and_keeps_the_id() {
        let mut state = with(vec![Bot::new(DOT, "Dot", "Nova")]);
        state.add_word(word("NOVA"), vec![1.0]);
        state
            .rename(DOT, "Atlas", word("ATLAS"), vec![3.0])
            .unwrap();
        let bot = state.bot_for_word("ATLAS").unwrap();
        assert_eq!((bot.id.as_str(), bot.name.as_str()), (DOT, "Nova"));
        assert_eq!(bot.alias_name.as_deref(), Some("Atlas"));
        assert_eq!(state.words, vec![word("ATLAS")]);
        assert_eq!(state.voice, vec![2.0]);
    }

    #[test]
    fn the_host_name_clears_the_alias() {
        let mut state = with(vec![Bot::new(DOT, "Dot", "Nova")]);
        state
            .rename(DOT, "Atlas", word("ATLAS"), vec![1.0])
            .unwrap();
        state.rename(DOT, "nova", word("NOVA"), vec![1.0]).unwrap();
        let bot = state.bot(DOT).unwrap();
        assert_eq!((bot.alias_name.clone(), bot.shown_name()), (None, "Nova"));
        assert_eq!(state.words, vec![word("NOVA")]);
    }

    #[test]
    fn a_new_host_name_needs_a_new_wake_word_unless_an_alias_is_set() {
        let mut state = with(vec![
            Bot::new(DOT, "Dot", "Nova"),
            Bot::new(GROK, "Grok Bot", "Grok"),
        ]);
        state.add_word(word("NOVA"), vec![1.0]);
        state.add_word(word("ATLAS"), vec![1.0]);
        state.bot_mut(GROK).unwrap().alias_name = Some("Atlas".into());
        state.set_host_name(DOT, "Luna").unwrap();
        state.set_host_name(GROK, "Grok Two").unwrap();
        assert_eq!(state.bot(DOT).unwrap().shown_name(), "Luna");
        assert_eq!(state.bot(GROK).unwrap().shown_name(), "Atlas");
        assert_eq!(state.words, vec![word("ATLAS")]);
    }

    #[test]
    fn an_alias_of_another_bot_is_taken() {
        let mut grok = Bot::new(GROK, "Grok Bot", "Grok");
        grok.alias_name = Some("Atlas".into());
        let state = with(vec![Bot::new(DOT, "Dot", "Nova"), grok]);
        assert!(state.check_name(DOT, "atlas").is_err());
        assert!(state.check_name(DOT, "Grok").is_ok());
    }

    #[test]
    fn the_sidebar_puts_the_primary_bot_then_pinned_bots_first() {
        let mut state = with(vec![
            Bot::new("A", "Dot", "Ada"),
            Bot::new("B", "Dot", "Bea"),
            Bot::new("C", "Dot", "Cy"),
        ]);
        state.bots[1].pinned = true;
        state.primary = Some("C".into());
        let order: Vec<&str> = state
            .sidebar_order()
            .iter()
            .map(|b| b.id.as_str())
            .collect();
        assert_eq!(order, ["C", "B", "A"]);
    }

    #[test]
    fn removing_a_bot_drops_its_wake_word_primary_and_page() {
        let mut state = with(vec![
            Bot::new(DOT, "Dot", "Nova"),
            Bot::new(GROK, "Grok Bot", "Grok"),
        ]);
        state.words = vec![
            Word {
                name: "NOVA".into(),
                threshold: 0.5,
            },
            Word {
                name: "GROK".into(),
                threshold: 0.5,
            },
        ];
        state.primary = Some(DOT.into());
        state.page = Some(DOT.into());
        assert_eq!(state.remove_bot(DOT).unwrap().name, "Nova");
        assert_eq!(
            state
                .words
                .iter()
                .map(|w| w.name.as_str())
                .collect::<Vec<_>>(),
            ["GROK"]
        );
        assert_eq!(
            (state.primary.as_deref(), state.page.as_deref()),
            (None, None)
        );
        assert!(state.remove_bot(DOT).is_err());
    }
}
