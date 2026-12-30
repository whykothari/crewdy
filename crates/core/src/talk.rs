//! Talk back and forth after one wake name: the time to answer after a bot spoke, and how the person cuts in while it
//! speaks. This has only the decisions. The microphone loop in `api` runs them.

use crate::api::{Crewdy, STATUS};
use crate::platform::{self, Sound};
use crate::settings;
use crate::speech::Listener;
use crate::state;
use std::time::{Duration, Instant};

/// Crewdy's own voice still sounds in the room for this long after it ends.
const TAIL: Duration = Duration::from_millis(500);
/// Crewdy learns how loud its own voice is in the microphone for this long before the person can cut in.
const LEARN_SECONDS: f32 = 0.8;
/// The person must be this much louder than Crewdy's own voice, for this long. With headphones the floor counts.
const LOUDER: f32 = 1.8;
const FLOOR: f32 = 0.012;
const CUT_SECONDS: f32 = 0.12;
/// The level of Crewdy's own voice halves in this time, so a loud start does not count for ever.
const HALF_SECONDS: f32 = 3.0;
/// Speech must go on for this long before it counts as an answer, so a click or a cough does not.
const ANSWER_SECONDS: f32 = 0.25;
/// The first words come before Crewdy knows that the person speaks, so the prompt starts this much earlier.
const LEAD_SECONDS: f32 = 0.7;
/// The most lines that Crewdy remembers as spoken. Only the ones that wait and the last one matter.
const KEPT: usize = 8;

/// A line that a bot says aloud, and where an answer to it goes.
#[derive(Clone, Debug, PartialEq)]
pub struct Talk {
    pub chat: String,
    pub text: String,
    /// The approval that the line asks for.
    pub approval: Option<String>,
    /// The person can answer it with no wake name. A message that they let Crewdy read again takes no answer.
    pub open: bool,
}

/// The last lines that bots said, newest last.
#[derive(Default)]
pub struct Talks(Vec<Talk>);

impl Talks {
    pub fn add(&mut self, talk: Talk) {
        self.0.push(talk);
        if self.0.len() > KEPT {
            self.0.remove(0);
        }
    }

    pub fn find(&self, text: &str) -> Option<&Talk> {
        self.0.iter().rev().find(|talk| talk.text == text)
    }
}

/// Finds the person's voice on top of Crewdy's own.
#[derive(Default)]
struct CutIn {
    heard: f32,
    own: f32,
    loud: f32,
}

impl CutIn {
    /// Takes the level of one piece of sound. True when the person speaks over Crewdy.
    fn hears(&mut self, level: f32, speech: bool, seconds: f32) -> bool {
        self.heard += seconds;
        let learns = self.heard < LEARN_SECONDS;
        let above = speech && level > (self.own * LOUDER).max(FLOOR);
        if learns || !above {
            self.own = level.max(self.own * 0.5f32.powf(seconds / HALF_SECONDS));
            self.loud = (self.loud - seconds).max(0.0);
            return false;
        }
        self.loud += seconds;
        self.loud >= CUT_SECONDS
    }
}

/// The loudness of a piece of sound, from 0 to 1.
fn level(samples: &[f32]) -> f32 {
    (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

/// What the microphone loop does with a piece of sound.
#[derive(Debug, PartialEq)]
pub enum Next {
    /// Nothing special. The wake names count.
    Listen,
    /// Crewdy hears itself, so the sound does not count.
    Ignore,
    /// The person answers this line, with no wake name.
    Start(Talk),
}

/// Where a talk is between one spoken line and the answer to it.
#[derive(Default)]
pub struct Conversation {
    cut: CutIn,
    line: Option<Talk>,
    ended: Option<Instant>,
    speech: f32,
}

impl Conversation {
    /// `speaking` is the line that sounds now, if any. `window` is how long the person has for an answer.
    fn next(&mut self, speaking: Option<Option<Talk>>, sound: (f32, bool, f32), window: Duration, cut_in: bool, now: Instant) -> Next {
        let (level, speech, seconds) = sound;
        if let Some(line) = speaking {
            if self.ended.take().is_some() || self.line != line {
                self.cut = CutIn::default();
            }
            self.line = line;
            self.speech = 0.0;
            if self.cut.hears(level, speech, seconds) && cut_in && self.line.is_some() {
                return self.start();
            }
            self.ended = None;
            return Next::Ignore;
        }
        if self.line.is_none() && self.ended.is_none() {
            return Next::Listen;
        }
        let ended = *self.ended.get_or_insert(now);
        if now - ended < TAIL {
            return Next::Ignore;
        }
        if self.line.is_none() || now - ended >= TAIL + window {
            return Next::Listen;
        }
        self.speech = if speech { self.speech + seconds } else { 0.0 };
        if self.speech >= ANSWER_SECONDS { self.start() } else { Next::Listen }
    }

    fn start(&mut self) -> Next {
        let line = self.line.take();
        *self = Self::default();
        line.map_or(Next::Listen, Next::Start)
    }

    /// True once, when the time for an answer is over.
    fn closes(&mut self, window: Duration, now: Instant) -> bool {
        let over = self.ended.is_some_and(|ended| now - ended >= TAIL + window);
        if over {
            let had_line = self.line.is_some();
            *self = Self::default();
            return had_line && !window.is_zero();
        }
        false
    }

    /// True while an answer needs no wake name.
    fn is_open(&self) -> bool {
        self.ended.is_some() && self.line.is_some()
    }
}

/// What the person says to end a talk.
const ENDINGS: [&str; 9] =
    ["thanks", "thank you", "that's all", "that is all", "no thanks", "no thank you", "stop", "goodbye", "bye"];
const YES: [&str; 8] = ["allow", "allow it", "yes", "yes allow it", "approve", "approve it", "go ahead", "yes go ahead"];
const NO: [&str; 8] = ["refuse", "refuse it", "no", "deny", "deny it", "don't", "don't do it", "do not do it"];

fn plain(text: &str) -> String {
    text.to_lowercase().chars().filter(|c| c.is_alphanumeric() || " '".contains(*c)).collect::<String>().trim().into()
}

/// True when the words end the talk and ask for nothing.
pub fn is_ending(text: &str) -> bool {
    ENDINGS.contains(&plain(text).as_str())
}

/// The decision about an approval in a short answer: "once" or "refuse". None when the words are not clear.
pub fn decision(text: &str) -> Option<&'static str> {
    let text = plain(text);
    YES.contains(&text.as_str()).then_some("once").or_else(|| NO.contains(&text.as_str()).then_some("refuse"))
}

/// The word and the rest of a prompt that starts with the name of another bot, such as "Rex, find a flight".
pub fn called(text: &str, words: impl Iterator<Item = String>) -> Option<(String, &str)> {
    let mut found: Vec<(String, &str)> = words
        .filter_map(|word| {
            let start = text.get(..word.len()).filter(|start| state::word(start) == word)?;
            let rest = &text[start.len()..];
            (rest.is_empty() || !rest.starts_with(char::is_alphanumeric))
                .then(|| (word, rest.trim_start_matches(|c: char| !c.is_alphanumeric())))
        })
        .collect();
    found.sort_by_key(|(word, _)| word.len());
    found.pop()
}

impl Crewdy {
    /// Looks at one piece of sound before the wake names do. Returns the line that the person answers now.
    pub(crate) fn follow(&self, talk: &mut Conversation, listener: &mut Listener, samples: &[f32], rate: i32) -> Next {
        let settings = settings::load();
        let window = Duration::from_secs(settings.follow_up_seconds.into());
        let speaking = platform::now_speaking().map(|text| self.talks.lock().unwrap().find(&text).filter(|talk| talk.open).cloned());
        let was_open = talk.is_open();
        if speaking.is_none() && !was_open && talk.ended.is_none() && talk.line.is_none() {
            self.set_answering(None);
            return Next::Listen;
        }
        let sound = (level(samples), listener.hears_speech(samples), samples.len() as f32 / rate as f32);
        let next = talk.next(speaking, sound, window, settings.cut_in, Instant::now());
        if next == Next::Ignore {
            // The person can cut in, so the last moment stays while Crewdy speaks.
            listener.forget(if talk.ended.is_none() { LEAD_SECONDS } else { 0.0 });
        }
        let closes = !matches!(next, Next::Start(_)) && talk.closes(window, Instant::now());
        let open = talk.line.as_ref().filter(|_| talk.is_open() && !window.is_zero());
        self.set_answering(open.map(|line| line.chat.as_str()));
        match &next {
            Next::Start(line) => {
                platform::hush();
                listener.start(&state::word(&self.name_of(&line.chat)), LEAD_SECONDS);
                self.show(STATUS, format!("Listening for {}", self.name_of(&line.chat)));
            }
            _ if closes => {
                self.host.play(Sound::Closed);
                self.show_idle();
            }
            _ if !was_open => {
                if let Some(line) = open {
                    self.show(STATUS, format!("{} listens for your answer", self.name_of(&line.chat)));
                }
            }
            _ => {}
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: f32 = 0.02;
    const WINDOW: Duration = Duration::from_secs(8);

    fn line() -> Talk {
        Talk { chat: "b1".into(), text: "Hi".into(), approval: None, open: true }
    }

    /// Plays levels in steps of 20 ms, and returns the seconds until the person cuts in.
    fn cuts_after(cut: &mut CutIn, levels: impl Iterator<Item = f32>) -> Option<f32> {
        levels.enumerate().find_map(|(at, level)| cut.hears(level, true, STEP).then_some((at + 1) as f32 * STEP))
    }

    #[test]
    fn crewdys_own_voice_does_not_cut_in_and_the_person_does_in_time() {
        let mut cut = CutIn::default();
        // The reply from the speakers goes up and down with each word and each pause.
        let own = (0..500).map(|at| if at % 40 < 30 { 0.05 + 0.03 * (at as f32 * 0.7).sin().abs() } else { 0.002 });
        assert_eq!(cuts_after(&mut cut, own), None);
        let person = cuts_after(&mut cut, std::iter::repeat_n(0.2, 50)).expect("the person cuts in");
        assert!(person < 0.2, "{person} seconds");
        // With headphones the microphone hears only the person, also when they speak softly.
        let mut cut = CutIn::default();
        assert_eq!(cuts_after(&mut cut, std::iter::repeat_n(0.0005, 100)), None);
        assert!(cuts_after(&mut cut, std::iter::repeat_n(0.03, 50)).is_some_and(|after| after < 0.2));
        assert!(!CutIn { heard: 5.0, ..CutIn::default() }.hears(0.5, false, 1.0));
    }

    #[test]
    fn an_answer_needs_no_wake_name_until_the_window_closes() {
        let start = Instant::now();
        let at = |seconds: f32| start + Duration::from_secs_f32(seconds);
        let (quiet, loud) = ((0.001, false, 0.1), (0.1, true, 0.1));
        let mut talk = Conversation::default();
        assert_eq!(talk.next(None, loud, WINDOW, true, at(0.0)), Next::Listen);
        assert_eq!(talk.next(Some(Some(line())), quiet, WINDOW, true, at(0.1)), Next::Ignore);
        // The end of Crewdy's own voice does not count as an answer.
        assert_eq!(talk.next(None, loud, WINDOW, true, at(1.0)), Next::Ignore);
        assert_eq!(talk.next(None, quiet, WINDOW, true, at(1.6)), Next::Listen);
        assert_eq!(talk.next(None, loud, WINDOW, true, at(1.7)), Next::Listen);
        assert!(talk.is_open() && !talk.closes(WINDOW, at(1.7)));
        assert_eq!(talk.next(None, loud, WINDOW, true, at(1.8)), Next::Listen);
        assert_eq!(talk.next(None, loud, WINDOW, true, at(1.9)), Next::Start(line()));
        assert!(!talk.is_open());

        let mut talk = Conversation::default();
        talk.next(Some(Some(line())), quiet, WINDOW, true, at(0.0));
        talk.next(None, quiet, WINDOW, true, at(1.0));
        assert!(!talk.closes(WINDOW, at(9.4)) && talk.closes(WINDOW, at(9.6)) && !talk.closes(WINDOW, at(9.7)));
        assert_eq!(talk.next(None, loud, WINDOW, true, at(9.8)), Next::Listen);
    }

    #[test]
    fn with_no_window_and_no_cut_in_only_the_wake_name_counts() {
        let start = Instant::now();
        let mut talk = Conversation::default();
        for step in 0..100u32 {
            let next = talk.next(Some(Some(line())), (0.3, true, 0.1), Duration::ZERO, false, start + STEP_100 * step);
            assert_eq!(next, Next::Ignore);
        }
        let after = start + Duration::from_secs(20);
        assert_eq!(talk.next(None, (0.3, true, 0.1), Duration::ZERO, false, after), Next::Ignore);
        assert_eq!(talk.next(None, (0.3, true, 0.5), Duration::ZERO, false, after + TAIL), Next::Listen);
        assert!(!talk.closes(Duration::ZERO, after + TAIL));
        // A voice sample from Settings is no line of a bot.
        assert_eq!(Conversation::default().next(Some(None), (0.3, true, 5.0), WINDOW, true, start), Next::Ignore);
    }

    const STEP_100: Duration = Duration::from_millis(100);

    #[test]
    fn short_answers_end_a_talk_or_decide() {
        assert!(is_ending("Thanks.") && is_ending("THAT'S ALL") && !is_ending("thanks, and book it"));
        assert_eq!((decision("Allow it."), decision("no"), decision("yes and delete the rest")), (Some("once"), Some("refuse"), None));
        let words = || ["NOVA", "REX", "NOVA TWO"].map(String::from).into_iter();
        assert_eq!(called("Rex, find a flight", words()), Some(("REX".into(), "find a flight")));
        assert_eq!(called("Nova two what is on", words()), Some(("NOVA TWO".into(), "what is on")));
        assert_eq!(called("Rexford is a town", words()), None);
        assert_eq!(called("Écrire", words()), None);
    }

    #[test]
    fn a_line_finds_its_chat_and_old_lines_go() {
        let mut talks = Talks::default();
        for chat in 0..10 {
            talks.add(Talk { chat: format!("b{chat}"), text: format!("line {}", chat % 9), approval: None, open: true });
        }
        assert_eq!(talks.find("line 0").unwrap().chat, "b9");
        assert!(talks.find("line 1").is_none() && talks.0.len() == KEPT);
    }
}
