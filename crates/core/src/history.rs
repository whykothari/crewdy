//! The prompts and replies of each bot. They stay in history.json across restarts.

use crate::state::now;
use crewdy_protocol::Exchange;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The newest exchanges that each bot keeps.
pub const LIMIT: usize = 200;

#[derive(Default)]
pub struct History {
    path: PathBuf,
    /// By bot ID, oldest first.
    bots: HashMap<String, Vec<Exchange>>,
}

impl History {
    /// A missing or bad file gives an empty history.
    pub fn load(path: &Path) -> Self {
        let bots = std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            path: path.into(),
            bots,
        }
    }

    fn save(&self) {
        if let Ok(bytes) = serde_json::to_vec(&self.bots) {
            let _ = std::fs::write(&self.path, bytes);
        }
    }

    pub fn all(&self) -> &HashMap<String, Vec<Exchange>> {
        &self.bots
    }

    pub fn of(&self, bot: &str) -> &[Exchange] {
        self.bots.get(bot).map_or(&[], Vec::as_slice)
    }

    pub fn add_prompt(&mut self, bot: &str, prompt: &str) {
        let exchanges = self.bots.entry(bot.into()).or_default();
        exchanges.push(Exchange {
            time: now(),
            prompt: prompt.into(),
            ..Exchange::default()
        });
        let extra = exchanges.len().saturating_sub(LIMIT);
        exchanges.drain(..extra);
        self.save();
    }

    /// The answer goes with the last prompt that has none, else it stands alone.
    pub fn add_answer(&mut self, bot: &str, answer: &str, choices: Vec<String>) {
        let exchanges = self.bots.entry(bot.into()).or_default();
        match exchanges.last_mut() {
            Some(last) if last.answer.is_empty() && !last.prompt.is_empty() => {
                last.answer = answer.into();
                last.choices = choices;
                last.answered = now();
            }
            _ => exchanges.push(Exchange {
                time: now(),
                answer: answer.into(),
                choices,
                answered: now(),
                ..Exchange::default()
            }),
        }
        self.save();
    }

    pub fn remove(&mut self, bot: &str) {
        if self.bots.remove(bot).is_some() {
            self.save();
        }
    }

    pub fn clear(&mut self) {
        self.bots.clear();
        let _ = std::fs::remove_file(&self.path);
    }

    /// The chat with one bot as plain text, or none when it is empty.
    pub fn transcript(&self, bot: &str, name: &str) -> Option<String> {
        let lines: Vec<String> = self
            .of(bot)
            .iter()
            .flat_map(|e| [("You", &e.prompt), (name, &e.answer)])
            .filter(|(_, line)| !line.is_empty())
            .map(|(who, line)| format!("{who}: {line}"))
            .collect();
        (!lines.is_empty()).then(|| lines.join("\n\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each test gets its own file, because tests run at the same time.
    fn temp(test: &str) -> History {
        let dir = std::env::temp_dir().join(format!("crewdy-history-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        History::load(&dir.join("history.json"))
    }

    #[test]
    fn an_answer_joins_its_prompt_and_survives_a_reload() {
        let mut history = temp("answer");
        history.add_prompt("b1", "hi");
        history.add_answer("b1", "hello", vec!["Yes".into()]);
        history.add_answer("b1", "again", Vec::new());
        let reloaded = History::load(&history.path);
        let exchanges = reloaded.of("b1");
        assert_eq!(exchanges.len(), 2);
        assert_eq!((exchanges[0].prompt.as_str(), exchanges[0].answer.as_str()), ("hi", "hello"));
        assert_eq!(exchanges[0].choices, ["Yes"]);
        assert_eq!(
            reloaded.transcript("b1", "Nova").unwrap(),
            "You: hi\n\nNova: hello\n\nNova: again"
        );
        assert!(reloaded.transcript("b2", "Ada").is_none());
    }

    #[test]
    fn each_bot_keeps_only_the_newest_exchanges() {
        let mut history = temp("limit");
        for n in 0..LIMIT + 5 {
            history.add_prompt("b1", &n.to_string());
        }
        assert_eq!(history.of("b1").len(), LIMIT);
        assert_eq!(history.of("b1")[0].prompt, "5");
    }
}
