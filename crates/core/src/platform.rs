//! The jobs that macOS and Linux each do in their own way.

use crate::harness::find_program;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rodio::DeviceSinkBuilder;
use rodio::buffer::SamplesBuffer;
use std::collections::VecDeque;
use std::num::NonZero;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
const VOLUME: f32 = 0.25;
const ATTACK_SECONDS: f32 = 0.003;

#[derive(Clone, Copy, Debug)]
pub enum Sound {
    Wake,
    Take,
    Sent,
    Refused,
    /// Crewdy does not listen for an answer any more.
    Closed,
}

/// Our own tones, because the macOS system sounds cannot ship on Linux.
fn samples(sound: Sound) -> Vec<f32> {
    let notes: &[(f32, f32)] = match sound {
        Sound::Wake => &[(1320.0, 0.12)],
        Sound::Take => &[(1760.0, 0.06)],
        Sound::Sent => &[(880.0, 0.08), (1320.0, 0.14)],
        Sound::Refused => &[(196.0, 0.3)],
        Sound::Closed => &[(660.0, 0.1), (440.0, 0.16)],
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

/// True for a path in the mount of an AppImage. The mount goes when Crewdy quits.
pub fn in_mount(path: &Path) -> bool {
    std::env::var_os("APPDIR").is_some_and(|mount| !mount.is_empty() && path.starts_with(mount))
}

/// The variables that point into the mount, each with the parts that do not, or none when nothing is left.
fn without_mount(mount: &Path, vars: impl Iterator<Item = (OsString, OsString)>) -> Vec<(OsString, Option<OsString>)> {
    vars.filter_map(|(name, value)| {
        let parts: Vec<PathBuf> = std::env::split_paths(&value).collect();
        let kept: Vec<&PathBuf> = parts.iter().filter(|part| !part.starts_with(mount) && !part.as_os_str().is_empty()).collect();
        let points = parts.iter().any(|part| part.starts_with(mount));
        points.then(|| (name, std::env::join_paths(kept).ok().filter(|kept| !kept.is_empty())))
    })
    .collect()
}

/// A command for a program of the system. An AppImage sets names such as LD_LIBRARY_PATH and PYTHONHOME to its own files,
/// and a program of the system does not start with those.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    if let Some(mount) = std::env::var_os("APPDIR").filter(|mount| !mount.is_empty()) {
        for (name, value) in without_mount(Path::new(&mount), std::env::vars_os()) {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
    }
    command
}

/// The file that starts this Crewdy again, also after it quits.
pub fn own_program() -> std::io::Result<PathBuf> {
    let program = std::env::current_exe()?;
    // Another AppImage, such as a terminal, can leave its own APPIMAGE here.
    let image = std::env::var_os("APPIMAGE").filter(|_| in_mount(&program));
    Ok(image.map_or(program, PathBuf::from))
}

/// Starts a program and does not wait for it here. A thread takes its end, or it stays in the list of processes.
fn start(command: &mut Command) -> std::io::Result<()> {
    let mut child = command.spawn()?;
    thread::spawn(move || child.wait());
    Ok(())
}

/// The words a minute of the macOS voice at speed 1.0.
const WORDS_A_MINUTE: f32 = 175.0;

/// A line that Crewdy reads aloud, or will read after the ones before it.
struct Spoken {
    text: String,
    command: Command,
}

/// The lines that wait, and the text and the process of the line that sounds now.
#[derive(Default)]
struct Speaker {
    waiting: VecDeque<Spoken>,
    now: Option<(String, Child)>,
}

static SPEAKER: Mutex<Speaker> = Mutex::new(Speaker { waiting: VecDeque::new(), now: None });
const MIC_CHECK: Duration = Duration::from_secs(2);
const WISH_WAIT: Duration = Duration::from_millis(500);
const SPEECH_TICK: Duration = Duration::from_millis(20);

/// The text that Crewdy reads aloud now. The listener ignores Crewdy's own voice.
pub fn now_speaking() -> Option<String> {
    let speaker = SPEAKER.lock().unwrap();
    let text = speaker.now.as_ref().map(|(text, _)| text.clone());
    text.or_else(|| speaker.waiting.front().map(|line| line.text.clone()))
}

/// Ends the line that sounds now, and drops the ones that wait.
pub fn hush() {
    let mut speaker = SPEAKER.lock().unwrap();
    speaker.waiting.clear();
    if let Some((_, child)) = &mut speaker.now {
        let _ = child.kill();
        // On Linux a service speaks, and it goes on after its command ends.
        if !cfg!(target_os = "macos") {
            let _ = start(command("spd-say").arg("--cancel"));
        }
    }
}

/// Reads the lines one after another, so two bots do not talk at the same time.
fn read_lines(changed: impl Fn()) {
    loop {
        {
            let mut speaker = SPEAKER.lock().unwrap();
            let sounds = speaker.now.as_mut().is_some_and(|(_, child)| matches!(child.try_wait(), Ok(None)));
            if !sounds {
                speaker.now = None;
                let Some(mut line) = speaker.waiting.pop_front() else { break };
                match line.command.spawn() {
                    Ok(child) => speaker.now = Some((line.text, child)),
                    Err(error) => eprintln!("speech: {error}"),
                }
                drop(speaker);
                changed();
                continue;
            }
        }
        thread::sleep(SPEECH_TICK);
    }
    changed();
}

/// Reads text aloud. No voice means the system voice. Speed 1.0 is the normal speed. It calls `changed` when a line
/// starts and when the last one ends.
pub fn speak(text: &str, voice: Option<&str>, speed: f32, changed: impl Fn() + Send + 'static) -> std::io::Result<()> {
    let program = if cfg!(target_os = "macos") { "say" } else { "spd-say" };
    let program = find_program(program).ok_or_else(|| std::io::Error::other(format!("{program} is not on this computer")))?;
    let mut command = command(program);
    if cfg!(target_os = "macos") {
        command.arg("-r").arg(format!("{:.0}", WORDS_A_MINUTE * speed));
        if let Some(voice) = voice {
            command.arg("-v").arg(voice);
        }
    } else {
        // Speech Dispatcher takes a rate from -100 to 100, with 0 as the normal speed. It must wait for the end of the
        // line, because Crewdy listens for the answer then.
        command.arg("--wait").arg("-r").arg(format!("{:.0}", ((speed - 1.0) * 100.0).clamp(-100.0, 100.0)));
        if let Some(voice) = voice {
            command.arg("-y").arg(voice);
        }
    }
    command.arg("--").arg(text);
    let idle = {
        let mut speaker = SPEAKER.lock().unwrap();
        let idle = speaker.now.is_none() && speaker.waiting.is_empty();
        speaker.waiting.push_back(Spoken { text: text.into(), command });
        idle
    };
    if idle {
        thread::spawn(move || read_lines(changed));
    }
    Ok(())
}

/// The English voices that speak can use.
pub fn voices() -> Vec<String> {
    let (program, flag) = if cfg!(target_os = "macos") {
        ("/usr/bin/say", "-v?")
    } else {
        ("spd-say", "-L")
    };
    let Ok(output) = command(program).arg(flag).output() else {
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

/// The text of a notification for notify-send. It reads `\` as the start of an escape, and the desktop reads tags. The
/// title needs none of this, because both show it as it is.
fn plain_body(text: &str) -> String {
    text.replace('\\', r"\\").replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Shows a system notification. The text goes in as an argument, so no text can run as a script.
pub fn notify(title: &str, text: &str) {
    let mut command = if cfg!(target_os = "macos") {
        let mut command = Command::new("/usr/bin/osascript");
        command.args(["-e", "on run {title, body}", "-e", "display notification body with title title", "-e", "end run", title, text]);
        command
    } else {
        let mut command = command("notify-send");
        command.args(["--", title, &plain_body(text)]);
        command
    };
    if let Err(error) = start(command.stdout(Stdio::null()).stderr(Stdio::null())) {
        eprintln!("notification: {error}");
    }
}

/// True when the person is not there: the screen is locked. False when the system does not say.
pub fn screen_locked() -> bool {
    let (program, args, locked) = if cfg!(target_os = "macos") {
        ("/usr/sbin/ioreg", ["-n", "Root", "-d1", "-a"].as_slice(), "<key>IOConsoleLocked</key><true/>")
    } else {
        ("loginctl", ["show-session", "auto", "-p", "LockedHint"].as_slice(), "LockedHint=yes")
    };
    let Ok(output) = command(program).args(args).stderr(Stdio::null()).output() else {
        return false;
    };
    String::from_utf8_lossy(&output.stdout).split_whitespace().collect::<String>().contains(locked)
}

/// The Downloads folder of the person. On Linux it can have another name, such as Téléchargements.
pub fn downloads() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_default();
    let named = if cfg!(target_os = "linux") {
        command("xdg-user-dir").arg("DOWNLOAD").stderr(Stdio::null()).output().map(|output| output.stdout).unwrap_or_default()
    } else {
        Vec::new()
    };
    downloads_in(&home, &String::from_utf8_lossy(&named))
}

/// xdg-user-dir gives the home folder when the person has no Downloads folder in its settings.
fn downloads_in(home: &Path, named: &str) -> PathBuf {
    let named = Path::new(named.trim_end_matches('\n'));
    if named.is_absolute() && named != home { named.into() } else { home.join("Downloads") }
}

pub fn open(url: &str) -> std::io::Result<()> {
    let program = if cfg!(target_os = "macos") {
        "/usr/bin/open"
    } else {
        "xdg-open"
    };
    start(command(program).arg(url))
}

/// Shows a file in its folder. It never opens the file, because a file that a bot made can be a program.
pub fn show_in_folder(path: &Path) -> std::io::Result<()> {
    if cfg!(target_os = "macos") {
        return start(command("/usr/bin/open").arg("-R").arg(path));
    }
    let folder = path.parent().ok_or(std::io::ErrorKind::NotFound)?;
    start(command("xdg-open").arg(folder))
}

/// The page of the system settings where the person allows the microphone. Linux has none.
pub const MICROPHONE_PAGE: Option<&str> =
    if cfg!(target_os = "macos") { Some("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone") } else { None };

/// Shows the folder window of the system, and waits for the person. None when they cancel it.
pub fn pick_folder() -> crate::Result<Option<String>> {
    let output = if cfg!(target_os = "macos") {
        let script = r#"POSIX path of (choose folder with prompt "Pick a folder for your bots")"#;
        // Without `activate` the window can open behind Crewdy.
        Command::new("/usr/bin/osascript").args(["-e", "activate", "-e", script]).output()?
    } else {
        let zenity = find_program("zenity").ok_or("Crewdy needs zenity to show folders. Install it, or type the folder.")?;
        command(zenity).args(["--file-selection", "--directory", "--title=Pick a folder for your bots"]).output()?
    };
    let error = String::from_utf8_lossy(&output.stderr);
    picked(output.status.success(), &String::from_utf8_lossy(&output.stdout), &error)
}

fn picked(ok: bool, path: &str, error: &str) -> crate::Result<Option<String>> {
    let path = path.trim_end_matches('\n');
    // osascript ends with error -128 after Cancel, and zenity ends with no path. zenity can print warnings that do not count.
    match (ok, path) {
        (true, path) if !path.is_empty() => Ok(Some(if path == "/" { path } else { path.trim_end_matches('/') }.into())),
        _ if cfg!(target_os = "macos") && !error.contains("(-128)") => Err(format!("The folder window did not open. {}", error.trim()).into()),
        _ => Ok(None),
    }
}

/// The programs on Linux that let the person pick a part of the screen, for each kind of desktop. `slurp` picks the part for
/// `grim`, so that pair goes through the shell.
const SCREEN_PROGRAMS: [(&str, &[&str]); 5] = [
    ("gnome-screenshot", &["--area", "--file"]),
    ("spectacle", &["--region", "--background", "--nonotify", "--output"]),
    ("flameshot", &["gui", "--raw", "--path"]),
    ("grim", &[]),
    ("scrot", &["--select", "--overwrite"]),
];

/// The person picks a part of the screen. Returns it as PNG, or None when they cancel it.
pub fn pick_screen() -> crate::Result<Option<Vec<u8>>> {
    let folder = std::env::temp_dir().join(format!("crewdy-screen-{}", crate::new_token()?));
    std::fs::create_dir(&folder)?;
    crate::only_mine(&folder)?;
    let file = folder.join("screen.png");
    let run = screen_command(&file).and_then(|mut command| Ok(command.stdin(Stdio::null()).output()?));
    let png = std::fs::read(&file).ok().filter(|png| !png.is_empty());
    let _ = std::fs::remove_file(&file);
    let _ = std::fs::remove_dir(&folder);
    let output = run?;
    let error = String::from_utf8_lossy(&output.stderr);
    // Each program ends in its own way after Cancel, and macOS writes a line only when it cannot take a picture.
    match png {
        None if cfg!(target_os = "macos") && error.contains("could not create image") => Err(error.trim().into()),
        png => Ok(png),
    }
}

fn screen_command(file: &Path) -> crate::Result<Command> {
    if cfg!(target_os = "macos") {
        let mut command = Command::new("/usr/sbin/screencapture");
        command.args(["-i", "-x", "-t", "png"]).arg(file);
        return Ok(command);
    }
    let found = SCREEN_PROGRAMS.iter().find_map(|(name, args)| {
        (*name != "grim" || find_program("slurp").is_some()).then(|| find_program(name)).flatten().map(|program| (*name, program, *args))
    });
    let (name, program, args) = found.ok_or("Crewdy found no program for screen pictures. Install gnome-screenshot, Spectacle, or grim and slurp.")?;
    let mut taker = command(if name == "grim" { Path::new("/bin/sh") } else { &program });
    if name == "grim" {
        taker.args(["-c", r#"part=$(slurp) && exec grim -g "$part" "$1""#, "sh"]);
    } else {
        taker.args(args);
    }
    taker.arg(file);
    Ok(taker)
}

/// What `crewdy quick` sends to the Crewdy that runs.
const QUICK: &[u8] = b"quick";

/// Makes this Crewdy the only one on its data folder. None when another one runs: it hears this and shows its window, or the
/// quick chat. Each start after this one connects to the listener.
pub fn claim(socket: &Path, quick: bool) -> std::io::Result<Option<UnixListener>> {
    // Two starts at once must not both find that no one answers. The lock ends with this function.
    let lock = File::create(socket.with_extension("lock"))?;
    lock.lock()?;
    if let Ok(mut other) = UnixStream::connect(socket) {
        if quick {
            let _ = other.write_all(QUICK);
        }
        return Ok(None);
    }
    // A Crewdy that ended leaves its file, and no one answers there.
    let _ = std::fs::remove_file(socket);
    UnixListener::bind(socket).map(Some)
}

/// Whether the other start of Crewdy wants the quick chat.
pub fn wants_quick(other: UnixStream) -> bool {
    let mut text = Vec::new();
    let _ = other.set_read_timeout(Some(WISH_WAIT));
    let _ = other.take(QUICK.len() as u64).read_to_end(&mut text);
    text == QUICK
}

/// A path as the one word of an Exec line. A desktop file reads its own escapes first and then the quotes, so each `\` is
/// there twice. A `%` starts a field code.
fn exec_word(path: &str) -> String {
    let quoted: String = path.chars().flat_map(|c| matches!(c, '"' | '`' | '$' | '\\').then_some('\\').into_iter().chain([c])).collect();
    format!("\"{}\"", quoted.replace('\\', r"\\").replace('%', "%%"))
}

/// Starts Crewdy when the person logs in: a LaunchAgent on macOS, an autostart entry on Linux.
pub fn set_launch_at_login(on: bool) -> std::io::Result<()> {
    let home = std::env::home_dir().ok_or_else(|| std::io::Error::other("no home folder"))?;
    let exe = own_program()?;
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
                "[Desktop Entry]\nType=Application\nName=Crewdy\nExec={}\nX-GNOME-Autostart-enabled=true\n",
                exec_word(&exe.display().to_string())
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

/// Listens until the first sound. A microphone is never fully silent, so only zeros mean that the system gives Crewdy no
/// sound.
pub fn check_mic() -> crate::Result<()> {
    let (_stream, audio, _) = open_mic()?;
    let start = Instant::now();
    while let Some(left) = MIC_CHECK.checked_sub(start.elapsed()) {
        if audio.recv_timeout(left)?.iter().any(|sample| *sample != 0.0) {
            return Ok(());
        }
    }
    Err("The system gives Crewdy no sound. Allow Crewdy to use the microphone.".into())
}

/// GNOME shows tray icons only with an extension.
pub fn is_gnome() -> bool {
    cfg!(target_os = "linux") && std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| desktop.to_uppercase().contains("GNOME"))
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
    fn a_picked_folder_has_no_slash_at_its_end_and_cancel_is_no_error() {
        assert_eq!(picked(true, "/Users/sam/My notes/\n", "").unwrap().as_deref(), Some("/Users/sam/My notes"));
        assert_eq!(picked(true, "/\n", "").unwrap().as_deref(), Some("/"));
        assert_eq!(picked(false, "", "50:60: execution error: User canceled. (-128)").unwrap(), None);
        assert_eq!(picked(false, "", "execution error: not allowed (-1743)").is_err(), cfg!(target_os = "macos"));
    }

    #[test]
    fn a_program_of_the_system_gets_nothing_from_the_mount() {
        let vars = [
            ("PATH", "/tmp/.mount_a/usr/bin:/usr/bin:/bin"), ("LD_LIBRARY_PATH", "/tmp/.mount_a/usr/lib:"), ("PYTHONHOME", "/tmp/.mount_a/usr/"),
            ("HOME", "/home/sam"), ("OTHER", "/tmp/.mount_ab::/x"), ("APPDIR", "/tmp/.mount_a"),
        ];
        let found = without_mount(Path::new("/tmp/.mount_a"), vars.iter().map(|(name, value)| (name.into(), value.into())));
        let wanted = [("PATH", Some("/usr/bin:/bin")), ("LD_LIBRARY_PATH", None), ("PYTHONHOME", None), ("APPDIR", None)];
        assert_eq!(found, wanted.map(|(name, value)| (name.into(), value.map(OsString::from))));
    }

    #[test]
    fn a_login_starts_a_program_with_any_name() {
        assert_eq!(exec_word("/opt/Crewdy 100%.AppImage"), r#""/opt/Crewdy 100%%.AppImage""#);
        assert_eq!(exec_word(r#"/a"b`c$d\e"#), r#""/a\\"b\\`c\\$d\\\\e""#);
    }

    #[test]
    fn a_notification_shows_the_text_as_it_is() {
        assert_eq!(plain_body(r"Is <b> & C:\new ok?"), r"Is &lt;b&gt; &amp; C:\\new ok?");
    }

    #[test]
    fn the_downloads_folder_has_the_name_of_the_person() {
        let named = |text| downloads_in(Path::new("/home/sam"), text);
        assert_eq!(named("/home/sam/Téléchargements\n"), Path::new("/home/sam/Téléchargements"));
        for text in ["", "/home/sam\n", "/home/sam/\n"] {
            assert_eq!(named(text), Path::new("/home/sam/Downloads"));
        }
    }

    #[test]
    fn only_one_of_many_starts_at_once_wins() {
        let socket = std::env::temp_dir().join(format!("crewdy-many-{}.sock", std::process::id()));
        std::fs::write(&socket, "").unwrap();
        let starts: Vec<_> = (0..8).map(|_| thread::spawn({ let socket = socket.clone(); move || claim(&socket, false).unwrap() })).collect();
        let first: Vec<UnixListener> = starts.into_iter().filter_map(|start| start.join().unwrap()).collect();
        assert_eq!(first.len(), 1);
        std::fs::remove_file(&socket).unwrap();
        std::fs::remove_file(socket.with_extension("lock")).unwrap();
    }

    #[test]
    fn a_second_start_reaches_the_first_one() {
        let socket = std::env::temp_dir().join(format!("crewdy-{}.sock", std::process::id()));
        let first = claim(&socket, false).unwrap().unwrap();
        for quick in [false, true] {
            assert!(claim(&socket, quick).unwrap().is_none());
            assert_eq!(wants_quick(first.accept().unwrap().0), quick);
        }
        drop(first);
        assert!(claim(&socket, false).unwrap().is_some());
        std::fs::remove_file(&socket).unwrap();
        std::fs::remove_file(socket.with_extension("lock")).unwrap();
    }

    #[test]
    fn every_tone_is_short_and_never_clips() {
        for sound in [Sound::Wake, Sound::Take, Sound::Sent, Sound::Refused, Sound::Closed] {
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
