//! The messages between the Crewdy backend and its frontends.
//!
//! This crate has serde types only, with no logic and no I/O. The backend and every frontend agree on these
//! shapes, so a change here is a change to the contract. JSON field names are the Rust field names.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The backend sends this event after any change. The frontend then asks for a new `View`.
pub const CHANGED: &str = "changed";
/// The backend sends this event with the number of the take while it records a wake name.
pub const TRAINING: &str = "training";
/// The backend sends this event with a menu command ID, such as "back".
pub const MENU: &str = "menu";

/// The number of status lines in `View::lines`.
pub const LINES: usize = 4;

/// One prompt and its answer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Exchange {
    pub time: u64,
    pub prompt: String,
    pub answer: String,
    #[serde(default)]
    pub choices: Vec<String>,
    /// When the answer came. The chat shows how long the bot took.
    #[serde(default)]
    pub answered: u64,
}

/// A harness that a bot can run on, such as Claude Code.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Harness {
    pub id: String,
    pub name: String,
}

/// One bot, as the sidebar and the chat show it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BotView {
    /// Never changes, so a rename keeps the chat.
    pub id: String,
    /// The name that Crewdy shows. It is also the wake word.
    pub name: String,
    pub harness: String,
    pub harness_name: String,
    /// The time of the last avatar change, or none for the letter avatar.
    pub avatar: Option<u64>,
    /// The voice that reads the replies. None is the voice in the settings.
    pub voice: Option<String>,
    pub speed: f32,
    /// Why the name cannot be a wake word, if it cannot.
    pub name_problem: Option<String>,
    /// The wake word is taught.
    pub has_word: bool,
    pub primary: bool,
    pub pinned: bool,
    pub hidden: bool,
    pub unread: bool,
}

/// Everything that the window shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    /// The ID of the bot on screen, or empty when there are no bots.
    pub page: String,
    /// In sidebar order: the primary bot, then pinned bots, then the others.
    pub bots: Vec<BotView>,
    pub harnesses: Vec<Harness>,
    /// The speech models are installed.
    pub models: bool,
    /// A voice print exists.
    pub voice: bool,
    /// Status, last prompt, last reply, and prompts this week.
    pub lines: [String; LINES],
    /// The exchanges of each bot by bot ID, oldest first.
    pub history: HashMap<String, Vec<Exchange>>,
    pub listening: bool,
}

/// App settings that are not about one bot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub launch_at_login: bool,
    pub menu_bar: bool,
    /// "system", "light", or "dark".
    pub appearance: String,
    /// The voice for a bot that has none of its own. None is the system voice.
    pub voice: Option<String>,
    pub speed: f32,
    pub speak_replies: bool,
    pub listening: bool,
    pub wake_sound: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            launch_at_login: false,
            menu_bar: true,
            appearance: "system".into(),
            voice: None,
            speed: 1.0,
            speak_replies: true,
            listening: true,
            wake_sound: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct About {
    pub version: String,
    pub data_folder: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_files_get_the_new_defaults() {
        let settings: Settings =
            serde_json::from_str(r#"{"appearance":"dark","tunnel_url":"https://old.example"}"#).unwrap();
        assert_eq!(settings.appearance, "dark");
        assert!(settings.listening && settings.speak_replies && settings.menu_bar);
    }

    #[test]
    fn an_old_exchange_without_choices_reads() {
        let exchange: Exchange = serde_json::from_str(r#"{"time":1,"prompt":"hi","answer":"yo"}"#).unwrap();
        assert_eq!((exchange.choices.len(), exchange.answered), (0, 0));
    }
}
