//! Runs the real models on speech from the macOS `say` command.
//! Run scripts/fetch-models.sh first.

use crewdy_core::bpe::Bpe;
use crewdy_core::{data_dir, models_dir};
use crewdy_core::speech::{ANSWER_MATCH, Engine, Event, Listener, SENTENCE, VOICE_MATCH, cosine};
use crewdy_core::state::{State, Word};
use sherpa_onnx::{LinearResampler, Wave};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

const RATE: i32 = 16_000;
const SPEEDS: [&str; 5] = ["140", "170", "200", "160", "185"];
const PROMPT: &str = "Nova. Please check the launch list for today.";

fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| Engine::load(&models_dir()).unwrap())
}

fn temp_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join("crewdy-flow-test");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn say(voice: &str, speed: &str, text: &str) -> Vec<f32> {
    let hash = text
        .bytes()
        .fold(0u64, |h, b| h.wrapping_mul(31).wrapping_add(u64::from(b)));
    let path = temp_dir().join(format!("{voice}-{speed}-{hash:x}.wav"));
    // The tests run in parallel, and say fails when two runs write one file.
    static SAY: Mutex<()> = Mutex::new(());
    let _one_at_a_time = SAY.lock().unwrap();
    if !path.exists() {
        let status = Command::new("/usr/bin/say")
            .args(["-v", voice, "-r", speed, "--data-format=LEI16@16000", "-o"])
            .arg(&path)
            .arg(text)
            .status()
            .unwrap();
        assert!(status.success());
    }
    Wave::read(path.to_str().unwrap())
        .unwrap()
        .samples()
        .to_vec()
}

fn enrolled(name: &str) -> (Word, Vec<f32>) {
    let takes: Vec<Vec<f32>> = SPEEDS.iter().map(|s| say("Samantha", s, name)).collect();
    let mut voice_audio = takes.concat();
    voice_audio.extend(say("Samantha", "175", SENTENCE));
    (
        engine().enroll(name, &takes, RATE).unwrap(),
        engine().embedding(RATE, &voice_audio).unwrap(),
    )
}

fn run(profile: (Word, Vec<f32>), audio: &[f32]) -> Vec<Event> {
    run_at(RATE, profile, audio)
}

fn run_at(rate: i32, profile: (Word, Vec<f32>), audio: &[f32]) -> Vec<Event> {
    let mut listener = Listener::new(engine(), rate).unwrap();
    listener.set_profile(&[profile.0], profile.1).unwrap();
    let lead = vec![0.0; RATE as usize / 2];
    let silence = vec![0.0; RATE as usize * 4];
    let all: Vec<f32> = lead.iter().chain(audio).chain(&silence).copied().collect();
    let all = match rate {
        RATE => all,
        _ => LinearResampler::create(RATE, rate)
            .unwrap()
            .resample(&all, true),
    };
    all.chunks(rate as usize / 50)
        .filter_map(|chunk| listener.push(chunk).unwrap())
        .collect()
}

#[test]
fn encodes_names_with_tokens_the_model_knows() {
    let dir = data_dir().join("models/sherpa-onnx-streaming-zipformer-en-2023-06-26");
    let bpe = Bpe::load(&dir.join("bpe.model")).unwrap();
    let tokens = std::fs::read_to_string(dir.join("tokens.txt")).unwrap();
    let known: Vec<&str> = tokens.lines().filter_map(|l| l.split(' ').next()).collect();
    for name in ["DUCK", "DOT", "GROK", "NOVA", "MISS NOVA"] {
        for token in bpe.encode(name).unwrap().split(' ') {
            assert!(known.contains(&token), "{name}: unknown token {token}");
        }
    }
    assert!(bpe.encode("").is_err());
    assert!(bpe.encode("D0t!").is_err());
}

#[test]
fn one_bad_take_does_not_fail_a_good_name() {
    let mut takes: Vec<Vec<f32>> = SPEEDS
        .iter()
        .map(|s| say("Samantha", s, "Domino"))
        .collect();
    takes[2] = vec![0.0; RATE as usize * 3];
    assert!(engine().enroll("Domino", &takes, RATE).is_ok());
    takes[4] = vec![0.0; RATE as usize * 3];
    assert!(engine().enroll("Domino", &takes, RATE).is_err());
}

#[test]
fn a_new_name_works_with_no_training() {
    let events = run(enrolled("Nova"), &say("Samantha", "175", PROMPT));
    let [Event::Woke(bot), Event::Prompt { text, voice, .. }] = events.as_slice() else {
        panic!("unexpected events: {events:?}");
    };
    assert_eq!(bot, "NOVA");
    // Only the edges matter here: the name must go, and the first words must stay.
    assert!(text.starts_with("PLEASE CHECK THE"), "prompt: {text}");
    assert!(text.ends_with("FOR TO DAY"), "prompt: {text}");
    assert!(*voice >= VOICE_MATCH, "voice score: {voice}");
}

#[test]
fn wakes_at_the_usual_mac_microphone_rate() {
    let events = run_at(48_000, enrolled("Nova"), &say("Samantha", "175", PROMPT));
    let [Event::Woke(bot), Event::Prompt { text, .. }] = events.as_slice() else {
        panic!("unexpected events: {events:?}");
    };
    assert_eq!(bot, "NOVA");
    assert!(text.starts_with("PLEASE CHECK THE"), "prompt: {text}");
}

#[test]
fn a_near_miss_gives_the_same_name_a_second_chance() {
    let (word, voice) = enrolled("Nova");
    let first = say("Samantha", "175", PROMPT);
    let again = say("Samantha", "140", PROMPT);
    let mut both = first.clone();
    both.extend(vec![0.0; RATE as usize]);
    both.extend(&again);
    let with = |threshold| {
        (
            Word {
                threshold,
                ..word.clone()
            },
            voice.clone(),
        )
    };
    // At some limit each try alone is a near miss, but the two tries together wake.
    let second_chance = [0.8, 0.6, 0.5, 0.4, 0.3, 0.25, 0.2, 0.15, 0.1]
        .into_iter()
        .find(|&t| {
            run(with(t), &first).is_empty()
                && run(with(t), &again).is_empty()
                && matches!(run(with(t), &both).first(), Some(Event::Woke(bot)) if bot == "NOVA")
        });
    assert!(second_chance.is_some(), "no limit gave a second chance");
}

#[test]
fn an_answer_with_no_wake_name_keeps_its_first_words() {
    let (word, voice) = enrolled("Nova");
    let mut listener = Listener::new(engine(), RATE).unwrap();
    listener.set_profile(&[word], voice).unwrap();
    let mut audio = vec![0.0; RATE as usize];
    audio.extend(say("Samantha", "175", "Please check the launch list for today."));
    audio.extend(vec![0.0; RATE as usize * 3]);
    // As in the talk module: speech for 0.25 seconds counts as an answer, which started up to 0.7 seconds before.
    let (mut speech, mut events) = (0, Vec::new());
    for chunk in audio.chunks(RATE as usize / 50) {
        if !listener.is_listening() && events.is_empty() {
            speech = if listener.hears_speech(chunk) { speech + 1 } else { 0 };
            if speech == 13 {
                listener.start("NOVA", 0.7);
            }
            continue;
        }
        events.extend(listener.push(chunk).unwrap());
    }
    let [Event::Prompt { bot, text, .. }] = events.as_slice() else {
        panic!("unexpected events: {events:?}");
    };
    assert_eq!(bot, "NOVA");
    assert!(text.starts_with("PLEASE CHECK THE"), "prompt: {text}");
}

#[test]
fn crewdy_knows_while_it_reads_aloud() {
    crewdy_core::platform::speak("Nova, this is a reply.", None, 1.0, || {}).unwrap();
    assert_eq!(crewdy_core::platform::now_speaking().as_deref(), Some("Nova, this is a reply."));
    let start = std::time::Instant::now();
    while crewdy_core::platform::now_speaking().is_some() {
        assert!(start.elapsed().as_secs() < 10, "reading aloud never ended");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[test]
fn another_speaker_fails_voice_match() {
    let events = run(enrolled("Nova"), &say("Daniel", "175", PROMPT));
    let [Event::Woke(_), Event::Prompt { voice, .. }] = events.as_slice() else {
        panic!("unexpected events: {events:?}");
    };
    assert!(*voice < VOICE_MATCH, "voice score: {voice}");
}

#[test]
fn speech_without_the_name_does_nothing() {
    let text = "Please check the launch list for today and send me the summary after lunch.";
    assert!(run(enrolled("Nova"), &say("Samantha", "175", text)).is_empty());
}

#[test]
fn state_keeps_words_and_averages_the_voice() {
    let path = temp_dir().join("state.json");
    let _ = std::fs::remove_file(&path);
    let mut state = State::load(&path).unwrap();
    state.add_word(
        Word {
            name: "DOT".into(),
            threshold: 0.3,
        },
        vec![1.0, 0.0],
        1,
    );
    state.add_word(
        Word {
            name: "DOT".into(),
            threshold: 0.2,
        },
        vec![0.0, 1.0],
        1,
    );
    assert_eq!(state.record_send(), 1);
    state.save(&path).unwrap();
    let state = State::load(&path).unwrap();
    assert_eq!(
        state.words,
        [Word {
            name: "DOT".into(),
            threshold: 0.2
        }]
    );
    assert_eq!(state.voice, [0.5, 0.5]);
    assert!((cosine(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-6);
}

#[test]
fn only_the_sentence_makes_the_print_of_the_sentence() {
    let read = |text: &str| engine().read_sentence(RATE, &say("Samantha", "175", text));
    assert!(read(SENTENCE).is_ok());
    assert!(read("What is the weather in Lisbon today, and do I need a coat for the evening?").is_err());
    assert!(engine().read_sentence(RATE, &vec![0.0; RATE as usize * 8]).is_err());
}

/// Prints the cost of one minute of room noise and talk with no wake name. Run with --ignored --nocapture.
#[test]
#[ignore]
fn wake_listening_cost() {
    let mut seed = 1u32;
    let mut hiss = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1u32 << 24) as f32 * 0.006 - 0.003
    };
    let noise: Vec<f32> = (0..RATE * 30).map(|_| hiss()).collect();
    let talk = say("Daniel", "175", &[SENTENCE; 6].join(" "));
    let talk: Vec<f32> = talk
        .iter()
        .cycle()
        .take(RATE as usize * 30)
        .copied()
        .collect();
    let mut listener = Listener::new(engine(), RATE).unwrap();
    let (word, voice) = enrolled("Nova");
    listener.set_profile(&[word], voice).unwrap();
    for (label, audio) in [("noise", &noise), ("talk", &talk)] {
        let start = std::time::Instant::now();
        for chunk in audio.chunks(320) {
            listener.push(chunk).unwrap();
        }
        let took = start.elapsed().as_secs_f32();
        println!(
            "{label}: {took:.2} s of work for 30 s of audio ({:.1}% of one core)",
            took / 30.0 * 100.0
        );
    }
}

/// The numbers behind `ANSWER_MATCH`: how many answers of the same voice and of other voices each voice print lets in.
#[test]
#[ignore]
fn answers_need_the_own_voice() {
    const VOICES: [&str; 8] = ["Samantha", "Daniel", "Karen", "Moira", "Tessa", "Rishi", "Kathy", "Fred"];
    const ANSWERS: [&str; 4] = [
        "Yes please do that for me and then tell me when the whole thing is done so I can look at it",
        "I think the second one looks better but could you make the title a bit shorter and more friendly",
        "Move the meeting to Thursday morning and ask Sam if he can bring the numbers from last week",
        "No wait send the summary to my sister first and book the table for seven people on Friday",
    ];
    let print_of = |voice: &str, names: &[&str], sentence: bool| {
        let mut state = State::default();
        for name in names {
            let takes = SPEEDS.map(|speed| say(voice, speed, name)).concat();
            let word = Word { name: name.to_string(), threshold: 0.0 };
            state.add_word(word, engine().embedding(RATE, &takes).unwrap(), 1);
        }
        if sentence {
            state.set_sentence(engine().read_sentence(RATE, &say(voice, "175", SENTENCE)).unwrap(), 1).ok();
        }
        state.voice_print(1)
    };
    let names = ["Nova", "Domino", "Miss Piper"];
    for (label, names, sentence) in [
        ("1 name", &names[..1], false), ("3 names", &names, false), ("1 name and a sentence", &names[..1], true), ("3 names and a sentence", &names, true),
    ] {
        let prints = VOICES.map(|voice| print_of(voice, names, sentence));
        for seconds in [1, 2, 4] {
            let (mut same, mut other) = (Vec::new(), Vec::new());
            for (speaker, voice) in VOICES.iter().enumerate() {
                for answer in ANSWERS {
                    let audio = say(voice, "175", answer);
                    let heard = engine().embedding(RATE, &audio[..audio.len().min(RATE as usize * seconds)]).unwrap();
                    for (owner, print) in prints.iter().enumerate() {
                        if owner == speaker { &mut same } else { &mut other }.push(cosine(&heard, print));
                    }
                }
            }
            let part = |scores: &[f32], limit| scores.iter().filter(|score| **score >= limit).count() as f32 * 100.0 / scores.len() as f32;
            for limit in [VOICE_MATCH, ANSWER_MATCH] {
                println!("print of {label}, {seconds} s, limit {limit}: same voice {:.0}%, other voices {:.1}%", part(&same, limit), part(&other, limit));
            }
            assert!(part(&other, ANSWER_MATCH) <= 5.0, "other voices get in");
        }
    }
}

#[test]
fn a_sentence_needs_the_voice_of_the_names() {
    const VOICES: [&str; 8] = ["Samantha", "Daniel", "Karen", "Moira", "Tessa", "Rishi", "Kathy", "Fred"];
    let read = VOICES.map(|voice| engine().embedding(RATE, &say(voice, "175", SENTENCE)).unwrap());
    let (mut own, mut other) = (0, 0);
    for name in ["Nova", "Domino", "Miss Piper"] {
        for (owner, voice) in VOICES.iter().enumerate() {
            let takes = SPEEDS.map(|speed| say(voice, speed, name)).concat();
            let word = Word { name: name.to_string(), threshold: 0.0 };
            let mut state = State::default();
            state.add_word(word, engine().embedding(RATE, &takes).unwrap(), 1);
            for (speaker, print) in read.iter().enumerate() {
                let taken = usize::from(state.set_sentence(print.clone(), 1).is_ok());
                if owner == speaker { own += taken } else { other += taken }
            }
        }
    }
    println!("the sentence after one name: own voice {own} of 24, other voices {other} of 168");
    assert!(own >= 21 && other <= 6, "own {own}, other {other}");
}
