//! The bots, their wake words, and the voice print, in state.json. Code loads the file at each use and saves it after
//! each change. There is no copy in memory, so the app and the `add` command can share the file.

use crate::speech::{SENTENCE_MATCH, cosine};
use crate::{Result, harness};
use crewdy_protocol::Sandbox;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const WEEK_SECONDS: u64 = 7 * 24 * 60 * 60;
pub const NAME_LENGTH: std::ops::RangeInclusive<usize> = 2..=20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub name: String,
    pub threshold: f32,
}

/// One Crewdy bot. Crewdy owns its name, wake word, avatar, voice, and chat. A harness does its work.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "StoredBot")]
pub struct Bot {
    /// Never changes, so a rename keeps the chat and the avatar.
    pub id: String,
    /// The shown name. It is also the wake word.
    pub name: String,
    /// The ID of the harness that answers for this bot.
    pub harness: String,
    /// The model and the effort for the agent, or empty for its default. They belong to this agent only.
    pub model: String,
    pub effort: String,
    /// The bot's job in one line. Its longer instructions are in bots/<id>/instructions.md.
    pub role: String,
    /// The mascot color that the person chose. None is a color from the ID.
    pub color: Option<String>,
    /// The time of the last avatar change. The image is avatars/<id>.png.
    pub avatar: Option<u64>,
    /// The voice that reads the replies. None is the voice in the settings.
    pub voice: Option<String>,
    /// The reading speed. None is the speed in the settings.
    pub speed: Option<f32>,
    /// Pinned bots sit at the top of the sidebar, under the primary bot.
    pub pinned: bool,
    /// A hidden bot leaves the sidebar but keeps its wake word. A new message brings it back.
    pub hidden: bool,
    /// A reply came while the person was not on this bot's page.
    pub unread: bool,
    /// The bot can speak an urgent message in quiet hours too.
    pub breaks_quiet: bool,
    /// The limits of its commands, or none for the ones in the settings.
    pub sandbox: Option<Sandbox>,
}

/// A bot as the file holds it. Files from before own bots have a host name in `name` and the Crewdy name in
/// `alias_name`, so the alias wins.
#[derive(Deserialize)]
struct StoredBot {
    id: String,
    name: String,
    #[serde(default)]
    alias_name: Option<String>,
    #[serde(default)]
    harness: Option<String>,
    #[serde(default)]
    model: String,
    #[serde(default)]
    effort: String,
    #[serde(default)]
    role: String,
    #[serde(default)]
    color: Option<String>,
    #[serde(default, alias = "alias_icon")]
    avatar: Option<u64>,
    #[serde(default)]
    voice: Option<String>,
    #[serde(default)]
    speed: Option<f32>,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    unread: bool,
    #[serde(default)]
    breaks_quiet: bool,
    #[serde(default)]
    sandbox: Option<Sandbox>,
}

impl From<StoredBot> for Bot {
    fn from(stored: StoredBot) -> Self {
        Self {
            id: stored.id,
            name: stored.alias_name.unwrap_or(stored.name),
            harness: stored
                .harness
                .filter(|id| harness::find(id).is_some())
                .unwrap_or_else(|| harness::DEFAULT.into()),
            model: Some(stored.model).filter(|model| harness::is_name(model)).unwrap_or_default(),
            effort: Some(stored.effort).filter(|effort| harness::is_name(effort)).unwrap_or_default(),
            role: stored.role,
            color: stored.color,
            avatar: stored.avatar,
            voice: stored.voice,
            speed: stored.speed,
            pinned: stored.pinned,
            hidden: stored.hidden,
            unread: stored.unread,
            breaks_quiet: stored.breaks_quiet,
            sandbox: stored.sandbox,
        }
    }
}

impl Bot {
    pub fn new(id: &str, name: &str, harness: &str) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            harness: harness.into(),
            model: String::new(),
            effort: String::new(),
            role: String::new(),
            color: None,
            avatar: None,
            voice: None,
            speed: None,
            pinned: false,
            hidden: false,
            unread: false,
            breaks_quiet: false,
            sandbox: None,
        }
    }

    pub fn word(&self) -> String {
        word(&self.name)
    }
}

/// The wake word of a bot or a chat with this name.
pub fn word(name: &str) -> String {
    name.trim().to_uppercase()
}

#[derive(Default, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub bots: Vec<Bot>,
    #[serde(default)]
    pub words: Vec<Word>,
    /// The voice print from the wake names.
    #[serde(default)]
    pub voice: Vec<f32>,
    /// The voice print from the sentence that the person read once.
    #[serde(default)]
    pub sentence: Vec<f32>,
    /// The voice model that made both prints. 0 in a file from before Crewdy wrote it down.
    #[serde(default)]
    pub voice_model: u64,
    #[serde(default)]
    pub sent: Vec<u64>,
    /// The bot page that the window showed last.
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

    /// Renames into place, because the menu bar app and the add command share this file.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let temp = path.with_extension("tmp");
        std::fs::write(&temp, serde_json::to_vec(self)?)?;
        Ok(std::fs::rename(temp, path)?)
    }

    pub fn bot(&self, id: &str) -> Option<&Bot> {
        self.bots.iter().find(|bot| bot.id == id)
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

    pub fn has_word(&self, name: &str) -> bool {
        self.words.iter().any(|w| w.name == word(name))
    }

    /// Cleans a name for the bot `id`, or says why it cannot be a wake word. Use an empty `id` for a new bot.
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
            return Err(format!("{} already uses this name", other.name).into());
        }
        Ok(name)
    }

    /// Adds a bot with no wake word yet, and returns its new ID.
    pub fn add_bot(&mut self, name: &str, harness: &str) -> Result<String> {
        let name = self.check_name("", name)?;
        if harness::find(harness).is_none() {
            return Err(format!("Crewdy has no harness {harness}").into());
        }
        let mut id = format!("bot-{:x}", nanos());
        while self.bot(&id).is_some() {
            id.push('x');
        }
        self.bots.push(Bot::new(&id, &name, harness));
        Ok(id)
    }

    pub fn set_harness(&mut self, id: &str, harness: &str) -> Result<()> {
        if harness::find(harness).is_none() {
            return Err(format!("Crewdy has no harness {harness}").into());
        }
        let bot = self.bot_mut(id)?;
        if bot.harness != harness {
            bot.harness = harness.into();
            // Another agent has other models.
            (bot.model, bot.effort) = Default::default();
        }
        Ok(())
    }

    /// Gives a bot a new name and the wake word that was trained for it.
    pub fn rename(&mut self, id: &str, name: &str, word: Word, voice: Vec<f32>, model: u64) -> Result<()> {
        let old = std::mem::replace(&mut self.bot_mut(id)?.name, name.into());
        self.forget_word(&old);
        self.add_word(word, voice, model);
        Ok(())
    }

    pub fn forget_word(&mut self, name: &str) {
        self.words.retain(|w| w.name != word(name));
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

    /// The page to show: the last page if its bot still exists, else the first bot in the sidebar.
    pub fn shown_page(&self) -> String {
        let order = self.sidebar_order();
        order
            .iter()
            .find(|bot| self.page.as_deref() == Some(bot.id.as_str()))
            .or(order.first())
            .map(|bot| bot.id.clone())
            .unwrap_or_default()
    }

    /// True when a voice print is here and `model` made it.
    pub fn knows_voice(&self, model: u64) -> bool {
        !(self.voice.is_empty() && self.sentence.is_empty()) && [0, model].contains(&self.voice_model)
    }

    /// What Crewdy compares a voice with: the names and the sentence, with the same weight. Empty with no print of this model.
    pub fn voice_print(&self, model: u64) -> Vec<f32> {
        if !self.knows_voice(model) {
            return Vec::new();
        }
        let unit = |print: &[f32]| {
            let length = print.iter().map(|x| x * x).sum::<f32>().sqrt().max(f32::EPSILON);
            print.iter().map(|x| x / length).collect::<Vec<_>>()
        };
        match (unit(&self.voice), unit(&self.sentence)) {
            (names, sentence) if names.len() == sentence.len() => names.iter().zip(&sentence).map(|(a, b)| a + b).collect(),
            (names, sentence) => if names.is_empty() { sentence } else { names },
        }
    }

    /// Prints of two models do not compare, so one of another model goes.
    fn use_model(&mut self, model: u64) {
        if !self.knows_voice(model) {
            (self.voice, self.sentence) = (Vec::new(), Vec::new());
        }
        self.voice_model = model;
    }

    /// Another person at the window must not get in the voice print, so the sentence must sound like the wake names.
    pub fn set_sentence(&mut self, print: Vec<f32>, model: u64) -> Result<()> {
        self.use_model(model);
        if !self.voice.is_empty() && cosine(&print, &self.voice) < SENTENCE_MATCH {
            return Err("This did not sound like the voice of your wake names. Read it again in the same voice, or teach a wake name again first.".into());
        }
        self.sentence = print;
        Ok(())
    }

    /// Forgets how the person sounds, and the wake names that they recorded. The bots and the chats stay.
    pub fn forget_voice(&mut self) {
        (self.voice, self.sentence, self.voice_model) = (Vec::new(), Vec::new(), 0);
        self.words.clear();
    }

    pub fn add_word(&mut self, word: Word, voice: Vec<f32>, model: u64) {
        self.use_model(model);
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

fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |t| t.as_nanos())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(name: &str) -> Word {
        Word {
            name: name.into(),
            threshold: 0.2,
        }
    }

    fn with(names: &[&str]) -> State {
        let mut state = State::default();
        for name in names {
            state.add_bot(name, harness::DEFAULT).unwrap();
        }
        state
    }

    #[test]
    fn a_new_or_old_file_starts_with_no_bots() {
        let dir = std::env::temp_dir().join(format!("crewdy-state-{}", nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");
        assert!(State::load(&path).unwrap().bots.is_empty());
        std::fs::write(&path, r#"{"words":[],"voice":[],"sent":[]}"#).unwrap();
        assert!(State::load(&path).unwrap().bots.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_old_imported_bot_keeps_its_crewdy_name_and_avatar() {
        let old = r#"{"bots":[{"id":"NOVA","service":"Dot","name":"Nova","icon":5,
            "alias_name":"Atlas","alias_icon":9,"pinned":true}],"words":[],"voice":[],"sent":[]}"#;
        let state: State = serde_json::from_str(old).unwrap();
        let bot = &state.bots[0];
        assert_eq!((bot.id.as_str(), bot.name.as_str()), ("NOVA", "Atlas"));
        assert_eq!((bot.avatar, bot.pinned), (Some(9), true));
        assert_eq!(bot.harness, harness::DEFAULT);
        let again: State = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        assert_eq!(again.bots, state.bots);
    }

    #[test]
    fn a_new_bot_gets_a_unique_id_and_a_known_harness() {
        let mut state = with(&["Nova", "Ada"]);
        assert_ne!(state.bots[0].id, state.bots[1].id);
        assert!(state.add_bot("Bea", "nope").is_err());
        assert!(state.add_bot("nova", harness::DEFAULT).is_err());
        let id = state.bots[0].id.clone();
        assert!(state.set_harness(&id, "nope").is_err());
        let bot = state.bot_mut(&id).unwrap();
        (bot.model, bot.effort) = ("m1".into(), "high".into());
        state.set_harness(&id, harness::DEFAULT).unwrap();
        assert_eq!(state.bot(&id).unwrap().model, "m1");
        state.set_harness(&id, "claude").unwrap();
        assert_eq!((state.bot(&id).unwrap().model.as_str(), state.bot(&id).unwrap().effort.as_str()), ("", ""));
    }

    #[test]
    fn a_name_must_be_a_new_english_word() {
        let state = with(&["Nova", "Grok"]);
        let nova = state.bots[0].id.clone();
        assert_eq!(
            state.check_name(&nova, "  Miss   Nova ").unwrap(),
            "Miss Nova"
        );
        assert_eq!(state.check_name(&nova, "nova").unwrap(), "nova");
        assert!(
            state
                .check_name(&nova, "grok")
                .unwrap_err()
                .to_string()
                .contains("Grok")
        );
        assert!(state.check_name(&nova, "N").is_err());
        assert!(state.check_name(&nova, "Nova2").is_err());
        assert!(state.check_name(&nova, "Zoë").is_err());
    }

    #[test]
    fn a_rename_moves_the_wake_word_and_keeps_the_id() {
        let mut state = with(&["Nova"]);
        let id = state.bots[0].id.clone();
        state.add_word(word("NOVA"), vec![1.0], 7);
        state.rename(&id, "Atlas", word("ATLAS"), vec![3.0], 7).unwrap();
        let bot = state.bot_for_word("ATLAS").unwrap();
        assert_eq!((bot.id.as_str(), bot.name.as_str()), (id.as_str(), "Atlas"));
        assert_eq!(state.words, vec![word("ATLAS")]);
        assert_eq!(state.voice, vec![2.0]);
    }

    #[test]
    fn prints_of_two_voice_models_never_mix() {
        let mut state = with(&["Nova"]);
        // A file from before Crewdy wrote the model down still works.
        state.voice = vec![0.0, 2.0];
        assert_eq!(state.voice_print(7), [0.0, 1.0]);
        assert!(state.set_sentence(vec![3.0, 0.0], 7).is_err() && state.sentence.is_empty(), "another voice");
        state.set_sentence(vec![4.0, 3.0], 7).unwrap();
        assert_eq!((state.voice_print(7), state.voice_model), (vec![0.8, 1.6], 7));
        assert!(!state.knows_voice(8) && state.voice_print(8).is_empty());
        state.add_word(word("NOVA"), vec![0.0, 4.0], 8);
        assert_eq!((&state.voice[..], state.sentence.is_empty(), state.voice_model), (&[0.0, 4.0][..], true, 8));
        state.add_word(word("REX"), vec![0.0, 2.0], 8);
        assert_eq!(state.voice, [0.0, 3.0]);
        state.forget_voice();
        assert!(state.words.is_empty() && !state.knows_voice(8) && state.bots.len() == 1);
        state.set_sentence(vec![1.0, 0.0], 8).unwrap();
        assert_eq!(state.voice_print(8), [1.0, 0.0]);
    }

    #[test]
    fn the_sidebar_puts_the_primary_bot_then_pinned_bots_first() {
        let mut state = with(&["Ada", "Bea", "Cy"]);
        state.bots[1].pinned = true;
        state.primary = Some(state.bots[2].id.clone());
        let order: Vec<&str> = state.sidebar_order().iter().map(|b| b.name.as_str()).collect();
        assert_eq!(order, ["Cy", "Bea", "Ada"]);
        assert_eq!(state.shown_page(), state.bots[2].id);
        state.page = Some(state.bots[0].id.clone());
        assert_eq!(state.shown_page(), state.bots[0].id);
        assert_eq!(State::default().shown_page(), "");
    }

    #[test]
    fn removing_a_bot_drops_its_wake_word_primary_and_page() {
        let mut state = with(&["Nova", "Grok"]);
        let (nova, grok) = (state.bots[0].id.clone(), state.bots[1].id.clone());
        state.words = vec![word("NOVA"), word("GROK")];
        state.primary = Some(nova.clone());
        state.page = Some(nova.clone());
        assert_eq!(state.remove_bot(&nova).unwrap().name, "Nova");
        assert_eq!(state.words, vec![word("GROK")]);
        assert_eq!((state.primary.as_deref(), state.page.as_deref()), (None, None));
        assert!(state.remove_bot(&nova).is_err());
        assert!(state.bot(&grok).is_some());
    }
}
