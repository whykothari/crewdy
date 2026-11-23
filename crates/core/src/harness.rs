//! A harness is the agent that does a bot's work, such as Claude Code, Codex, or Grok Build. Crewdy owns the bot:
//! its name, wake word, avatar, voice, and chat. The harness only answers prompts.
//!
//! Only the stub harness exists now. Issue 1 adds the real ones.

use crate::Result;
use crewdy_protocol::Harness as HarnessInfo;

/// The harness of a new bot, and of a bot from an older state file.
pub const DEFAULT: &str = Stub::ID;

pub struct Reply {
    pub text: String,
    /// Short answers that the chat shows as buttons.
    pub choices: Vec<String>,
}

pub trait Harness: Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    /// Sends one prompt from the bot named `bot` and waits for the answer. Runs off the main thread.
    fn ask(&self, bot: &str, prompt: &str) -> Result<Reply>;
}

/// Answers each prompt at once with the same text, so the app works end to end with no agent.
pub struct Stub;

impl Stub {
    const ID: &str = "stub";
}

impl Harness for Stub {
    fn id(&self) -> &'static str {
        Self::ID
    }

    fn name(&self) -> &'static str {
        "No agent yet"
    }

    fn ask(&self, bot: &str, _prompt: &str) -> Result<Reply> {
        Ok(Reply {
            text: format!(
                "I am {bot}, and I have no agent yet, so I cannot do this. \
                 Soon Crewdy can run me on Claude Code, Codex, or Grok Build."
            ),
            choices: Vec::new(),
        })
    }
}

const ALL: &[&dyn Harness] = &[&Stub];

pub fn find(id: &str) -> Option<&'static dyn Harness> {
    ALL.iter().copied().find(|harness| harness.id() == id)
}

pub fn list() -> Vec<HarnessInfo> {
    ALL.iter()
        .map(|harness| HarnessInfo {
            id: harness.id().into(),
            name: harness.name().into(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_harness_exists_and_answers() {
        let stub = find(DEFAULT).unwrap();
        let reply = stub.ask("Nova", "hello").unwrap();
        assert!(reply.text.starts_with("I am Nova"));
        assert!(find("nope").is_none());
        assert_eq!(list()[0].id, DEFAULT);
    }
}
