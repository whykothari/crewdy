//! The jobs that macOS and Linux each do in their own way.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rodio::DeviceSinkBuilder;
use rodio::buffer::SamplesBuffer;
use std::num::NonZero;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::thread;

const RATE: u32 = 48_000;
const VOLUME: f32 = 0.25;
const ATTACK_SECONDS: f32 = 0.003;

#[derive(Clone, Copy, Debug)]
pub enum Sound {
    Wake,
    Take,
    Sent,
    Refused,
}

/// Our own tones, because the macOS system sounds cannot ship on Linux.
fn samples(sound: Sound) -> Vec<f32> {
    let notes: &[(f32, f32)] = match sound {
        Sound::Wake => &[(1320.0, 0.12)],
        Sound::Take => &[(1760.0, 0.06)],
        Sound::Sent => &[(880.0, 0.08), (1320.0, 0.14)],
        Sound::Refused => &[(196.0, 0.3)],
    };
    let rate = RATE as f32;
    notes
        .iter()
        .flat_map(|&(hertz, seconds)| {
            let count = (rate * seconds) as usize;
            (0..count).map(move |i| {
                let time = i as f32 / rate;
                let attack = (time / ATTACK_SECONDS).min(1.0);
                let decay = (1.0 - i as f32 / count as f32).powi(2);
                VOLUME * attack * decay * (std::f32::consts::TAU * hertz * time).sin()
            })
        })
        .collect()
}

/// Plays on one long-lived output, so a tone starts with no delay.
pub fn play(sound: Sound) {
    static PLAYER: OnceLock<Sender<Sound>> = OnceLock::new();
    let player = PLAYER.get_or_init(|| {
        let (sender, sounds) = channel::<Sound>();
        thread::spawn(move || {
            let mut sink = match DeviceSinkBuilder::open_default_sink() {
                Ok(sink) => sink,
                Err(error) => return eprintln!("speaker: {error}"),
            };
            sink.log_on_drop(false);
            for sound in sounds {
                sink.mixer().add(SamplesBuffer::new(
                    NonZero::<u16>::MIN,
                    NonZero::new(RATE).expect("rate is not zero"),
                    samples(sound),
                ));
            }
        });
        sender
    });
    let _ = player.send(sound);
}

/// The words a minute of the macOS voice at speed 1.0.
const WORDS_A_MINUTE: f32 = 175.0;

/// The read-aloud processes that may still run, so the listener can ignore Crewdy's own voice.
static SPEAKING: Mutex<Vec<Child>> = Mutex::new(Vec::new());

/// True while Crewdy reads text aloud.
pub fn is_speaking() -> bool {
    let mut speaking = SPEAKING.lock().unwrap();
    speaking.retain_mut(|child| matches!(child.try_wait(), Ok(None)));
    !speaking.is_empty()
}

/// Reads text aloud. No voice means the system voice. Speed 1.0 is the normal speed.
pub fn speak(text: &str, voice: Option<&str>, speed: f32) -> std::io::Result<()> {
    let mut command = if cfg!(target_os = "macos") {
        let mut say = Command::new("/usr/bin/say");
        say.arg("-r").arg(format!("{:.0}", WORDS_A_MINUTE * speed));
        if let Some(voice) = voice {
            say.arg("-v").arg(voice);
        }
        say
    } else {
        let mut say = Command::new("spd-say");
        // Speech Dispatcher takes a rate from -100 to 100, with 0 as the normal speed.
        say.arg("-r").arg(format!(
            "{:.0}",
            ((speed - 1.0) * 100.0).clamp(-100.0, 100.0)
        ));
        if let Some(voice) = voice {
            say.arg("-y").arg(voice);
        }
        say
    };
    let child = command.arg("--").arg(text).spawn()?;
    SPEAKING.lock().unwrap().push(child);
    Ok(())
}

/// The English voices that speak can use.
pub fn voices() -> Vec<String> {
    let (program, flag) = if cfg!(target_os = "macos") {
        ("/usr/bin/say", "-v?")
    } else {
        ("spd-say", "-L")
    };
    let Ok(output) = Command::new(program).arg(flag).output() else {
        return Vec::new();
    };
    parse_voices(&String::from_utf8_lossy(&output.stdout))
}

/// A code such as en, en_US, or en-GB.
fn is_language(word: &str) -> bool {
    let (language, region) = word.split_once(['_', '-']).unwrap_or((word, ""));
    (2..=3).contains(&language.len())
        && language.chars().all(|c| c.is_ascii_lowercase())
        && region.chars().all(|c| c.is_ascii_alphanumeric())
}

/// macOS lines are "Name  en_US  # sample". Speech Dispatcher lines are "NAME  LANGUAGE  VARIANT".
fn parse_voices(list: &str) -> Vec<String> {
    let mut voices: Vec<String> = list
        .lines()
        .filter_map(|line| {
            let words: Vec<&str> = line.split('#').next()?.split_whitespace().collect();
            let at = words.iter().rposition(|word| is_language(word))?;
            (at > 0 && words[at].starts_with("en")).then(|| words[..at].join(" "))
        })
        .collect();
    voices.sort();
    voices.dedup();
    voices
}

/// Shows a system notification. The text goes in as an argument, so no text can run as a script.
pub fn notify(title: &str, text: &str) {
    let mut command = if cfg!(target_os = "macos") {
        let mut command = Command::new("/usr/bin/osascript");
        command.args(["-e", "on run {title, body}", "-e", "display notification body with title title", "-e", "end run"]);
        command
    } else {
        let mut command = Command::new("notify-send");
        command.arg("--");
        command
    };
    match command.args([title, text]).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        Ok(mut child) => drop(thread::spawn(move || child.wait())),
        Err(error) => eprintln!("notification: {error}"),
    }
}

/// True when the person is not there: the screen is locked. False when the system does not say.
pub fn screen_locked() -> bool {
    let (program, args, locked) = if cfg!(target_os = "macos") {
        ("/usr/sbin/ioreg", ["-n", "Root", "-d1", "-a"].as_slice(), "<key>IOConsoleLocked</key><true/>")
    } else {
        ("loginctl", ["show-session", "self", "-p", "LockedHint"].as_slice(), "LockedHint=yes")
    };
    let Ok(output) = Command::new(program).args(args).stderr(Stdio::null()).output() else {
        return false;
    };
    String::from_utf8_lossy(&output.stdout).split_whitespace().collect::<String>().contains(locked)
}

/// The Downloads folder of the person.
pub fn downloads() -> PathBuf {
    std::env::home_dir().unwrap_or_default().join("Downloads")
}

pub fn open(url: &str) -> std::io::Result<()> {
    let program = if cfg!(target_os = "macos") {
        "/usr/bin/open"
    } else {
        "xdg-open"
    };
    Command::new(program).arg(url).spawn().map(drop)
}

/// Starts Crewdy when the person logs in: a LaunchAgent on macOS, an autostart entry on Linux.
pub fn set_launch_at_login(on: bool) -> std::io::Result<()> {
    let home = std::env::home_dir().ok_or_else(|| std::io::Error::other("no home folder"))?;
    let exe = std::env::current_exe()?;
    let (path, text) = if cfg!(target_os = "macos") {
        (
            home.join("Library/LaunchAgents/com.whykothari.crewdy.plist"),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n    <key>Label</key>\n    <string>com.whykothari.crewdy</string>\n    <key>ProgramArguments</key>\n    <array><string>{}</string></array>\n    <key>RunAtLoad</key>\n    <true/>\n</dict>\n</plist>\n",
                exe.display()
            ),
        )
    } else {
        (
            home.join(".config/autostart/crewdy.desktop"),
            format!(
                "[Desktop Entry]\nType=Application\nName=Crewdy\nExec=\"{}\"\nX-GNOME-Autostart-enabled=true\n",
                exe.display()
            ),
        )
    };
    if !on {
        return match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    std::fs::create_dir_all(
        path.parent()
            .ok_or_else(|| std::io::Error::other("no folder"))?,
    )?;
    std::fs::write(path, text)
}

/// Opens the default microphone. The receiver gets mono samples at the returned rate. Audio stops when the stream
/// drops.
pub fn open_mic() -> crate::Result<(cpal::Stream, Receiver<Vec<f32>>, i32)> {
    let device = cpal::default_host()
        .default_input_device()
        .ok_or("no microphone")?;
    let config = device.default_input_config()?;
    let (rate, channels) = (config.sample_rate() as i32, config.channels() as usize);
    let (sender, receiver) = channel();
    let stream = device.build_input_stream(
        config.into(),
        move |data: &[f32], _: &_| {
            let _ = sender.send(
                data.chunks(channels)
                    .map(|f| f.iter().sum::<f32>() / channels as f32)
                    .collect(),
            );
        },
        |error| eprintln!("microphone: {error}"),
        None,
    )?;
    stream.play()?;
    Ok((stream, receiver, rate))
}

/// The input rate, read from the device settings without opening the microphone.
pub fn mic_rate() -> crate::Result<i32> {
    let device = cpal::default_host()
        .default_input_device()
        .ok_or("no microphone")?;
    Ok(device.default_input_config()?.sample_rate() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_english_voices_are_listed_once() {
        let mac = "Albert              en_US    # Hello! My name is Albert.\n\
                   Alice               it_IT    # Ciao!\n\
                   Eddy (English (UK)) en_GB    # Hello!\n\
                   Albert              en_US    # Again\n";
        assert_eq!(parse_voices(mac), ["Albert", "Eddy (English (UK))"]);
        let linux = "NAME                 LANGUAGE     VARIANT\nenglish              en           none\ngerman               de           none\n";
        assert_eq!(parse_voices(linux), ["english"]);
    }

    #[test]
    fn every_tone_is_short_and_never_clips() {
        for sound in [Sound::Wake, Sound::Take, Sound::Sent, Sound::Refused] {
            let tone = samples(sound);
            assert!(tone.len() < RATE as usize / 2, "{sound:?} is too long");
            assert!(tone.iter().all(|s| s.abs() <= VOLUME), "{sound:?} clips");
            assert!(
                tone.last().is_some_and(|s| s.abs() < 0.01),
                "{sound:?} clicks"
            );
        }
    }
}
