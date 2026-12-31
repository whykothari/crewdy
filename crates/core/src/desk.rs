//! What Crewdy does outside its own window: it types what the person says while they hold a key, and it takes a picture of a
//! part of the screen. The keys, the windows, and the typing itself need the system, so they are in the app.

use crate::api::{Crewdy, STATUS};
use crate::platform::{self, Sound};
use crate::speech::Engine;
use crate::state::State;
use crate::{Result, models_dir, settings, state_path};
use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use crewdy_protocol::Picture;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;

/// The key that a person can hold to speak a text.
pub const HOLD_KEYS: [&str; 2] = ["fn", "right_option"];
/// The keys that open the quick chat.
pub const QUICK_KEYS: [&str; 3] = ["ctrl+option+space", "option+space", "cmd+shift+space"];
/// A key that is down for longer than this hangs, so its text does not count. The sound does not fill the memory either.
pub const HOLD_SECONDS: usize = 180;
/// Sounds that people make while they think.
const FILLERS: [&str; 6] = ["um", "uh", "uhm", "erm", "hmm", "mm"];
/// Marks that people say. "Period" is also a word, so it counts only at the end.
const MARKS: [(&str, &str); 6] =
    [("question mark", "?"), ("exclamation mark", "!"), ("exclamation point", "!"), ("full stop", "."), ("comma", ","), ("colon", ":")];

/// The key that the person holds now to speak a text.
#[derive(Default)]
pub struct Hold {
    on: AtomicBool,
    cancelled: AtomicBool,
}

impl Hold {
    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }
}

/// The sound of the text so far.
#[derive(Default)]
pub struct Held(Option<Vec<f32>>);

impl Held {
    pub fn add(&mut self, samples: &[f32], rate: i32) {
        let audio = self.0.get_or_insert_default();
        let room = (rate as usize * HOLD_SECONDS).saturating_sub(audio.len());
        audio.extend(samples.iter().take(room));
    }

    pub fn has_sound(&self) -> bool {
        self.0.is_some()
    }

    pub fn take(&mut self) -> Option<Vec<f32>> {
        self.0.take()
    }
}

/// The words that the speech model heard as a person writes them. It takes out filler sounds and doubled words, puts in the
/// marks that the person said, and writes names and sentence starts with a capital. It makes no new line, because in a
/// terminal a new line starts the command.
fn clean(heard: &str, names: &[String]) -> String {
    let lower = heard.to_lowercase();
    let mut words: Vec<&str> = lower.split_whitespace().filter(|word| !FILLERS.contains(word)).collect();
    // People do say these two twice.
    words.dedup_by(|a, b| a == b && !["that", "had"].contains(a));
    let ends = words.last() == Some(&"period") && words.len() > 1;
    if ends {
        words.pop();
    }
    let mut text = String::new();
    let mut at = 0;
    while at < words.len() {
        let mark = MARKS.iter().find(|(said, _)| words[at..].iter().copied().take(said.split(' ').count()).eq(said.split(' ')));
        // A mark needs a word before it.
        if let Some((said, mark)) = mark.filter(|_| text.ends_with(char::is_alphanumeric)) {
            text.push_str(mark);
            at += said.split(' ').count();
            continue;
        }
        let starts = text.is_empty() || text.ends_with(['.', '?', '!']);
        if !text.is_empty() {
            text.push(' ');
        }
        let word = words[at];
        let name = names.iter().find(|name| name.eq_ignore_ascii_case(word));
        match name {
            Some(name) => text.push_str(name),
            None if starts || word == "i" || word.starts_with("i'") => text.extend(word.char_indices().map(|(n, c)| if n == 0 { c.to_ascii_uppercase() } else { c })),
            None => text.push_str(word),
        }
        at += 1;
    }
    if ends && text.ends_with(char::is_alphanumeric) {
        text.push('.');
    }
    text
}

impl Crewdy {
    /// The person holds the key down. The next sound is a text, and no wake name.
    pub fn start_hold(&'static self) {
        if !Engine::models_installed(&models_dir()) {
            self.host.play(Sound::Refused);
            return self.show(STATUS, "Get the speech models in the Setup checklist".into());
        }
        if self.host.in_password_box() {
            return self.no_password();
        }
        platform::hush();
        self.hold.cancelled.store(false, Ordering::Relaxed);
        self.hold.on.store(true, Ordering::Relaxed);
        if settings::load().wake_sound {
            self.host.play(Sound::Take);
        }
        self.show(STATUS, "Listening for your text".into());
    }

    /// The person let go of the key. `cancelled` says that they pressed another key with it, so they did not mean to speak.
    pub fn end_hold(&self, cancelled: bool) {
        self.hold.cancelled.store(cancelled, Ordering::Relaxed);
        self.hold.on.store(false, Ordering::Relaxed);
        self.show_idle();
    }

    /// The sound from just before the person let go is still on its way, and the last word is in it.
    pub(crate) fn end_held(&self, held: &mut Held, engine: &Engine, rate: i32, mic: &Receiver<Vec<f32>>) {
        if held.has_sound() {
            mic.try_iter().for_each(|samples| held.add(&samples, rate));
        }
        if let Some(audio) = held.take() {
            self.type_held(engine, rate, &audio);
        }
    }

    fn no_password(&self) {
        self.host.play(Sound::Refused);
        self.host.notify("Crewdy types in no password box", "Click another box, then hold the key again.");
    }

    /// Types what the person said while they held the key. Crewdy keeps neither the sound nor the text.
    fn type_held(&self, engine: &Engine, rate: i32, audio: &[f32]) {
        if self.hold.cancelled.load(Ordering::Relaxed) {
            return;
        }
        let names: Vec<String> = State::load(&state_path()).unwrap_or_default().bots.into_iter().map(|bot| bot.name).collect();
        let text = clean(&engine.hear(rate, audio), &names);
        if text.is_empty() {
            return self.host.play(Sound::Refused);
        }
        // The words can be a password, so they do not go in the clipboard either.
        if self.host.in_password_box() {
            return self.no_password();
        }
        if let Err(error) = self.host.type_text(&text) {
            self.host.play(Sound::Refused);
            let copied = self.host.copy(text).is_ok();
            self.host.notify("Crewdy could not type", &format!("{error}{}", if copied { " Your text is copied, so you can paste it." } else { "" }));
        }
    }

    /// The person picks a part of the screen. None when they cancel it.
    pub(crate) fn pick_screen(&self) -> Result<Option<Picture>> {
        let png = self.host.pick_screen()?;
        Ok(png.map(|png| Picture { name: "Screen.png".into(), data: BASE64_STANDARD.encode(png) }))
    }

    /// The person picks a part of the screen for the quick chat, which takes it when it opens. False when they cancel it.
    pub fn keep_picture(&self) -> Result<bool> {
        let picture = self.pick_screen()?;
        let kept = picture.is_some();
        *self.picture.lock().unwrap() = picture;
        self.changed();
        Ok(kept)
    }

    /// The quick chat closed, so nobody wants the picture any more.
    pub fn drop_picture(&self) {
        *self.picture.lock().unwrap() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spoken_text_reads_as_a_written_one() {
        let names = ["Nova".to_string()];
        for (heard, text) in [
            ("UM CAN YOU SEND THE THE REPORT TO NOVA QUESTION MARK", "Can you send the report to Nova?"),
            ("HELLO NOVA COMMA I'M LATE FULL STOP SEE YOU SOON PERIOD", "Hello Nova, I'm late. See you soon."),
            ("IT WAS A LONG PERIOD OF TIME", "It was a long period of time"),
            ("I THINK THAT THAT HELPS", "I think that that helps"),
            ("COMMA", "Comma"),
            ("PERIOD", "Period"),
            ("UH", ""),
            ("", ""),
        ] {
            assert_eq!(clean(heard, &names), text, "{heard}");
        }
        assert!(!clean("LIST FILES NEW LINE NEW PARAGRAPH", &names).contains('\n'));
    }

    #[test]
    fn a_long_hold_stops_to_grow() {
        let mut held = Held::default();
        assert_eq!(held.take(), None);
        for _ in 0..HOLD_SECONDS + 5 {
            held.add(&[0.5; 100], 100);
        }
        assert_eq!(held.take().map(|audio| audio.len()), Some(HOLD_SECONDS * 100));
        assert_eq!(held.take(), None);
    }
}
