use crate::{Result, bpe::Bpe, state::Word};
use sherpa_onnx::{
    KeywordSpotter, KeywordSpotterConfig, LinearResampler, OnlineRecognizer,
    OnlineRecognizerConfig, OnlineStream, SileroVadModelConfig, SpeakerEmbeddingExtractor,
    SpeakerEmbeddingExtractorConfig, VadModelConfig, VoiceActivityDetector,
};
use std::collections::VecDeque;
use std::path::Path;

pub const SPEECH_MODEL: &str = "sherpa-onnx-streaming-zipformer-en-2023-06-26";
const ENCODER: &str = "encoder-epoch-99-avg-1-chunk-16-left-128.int8.onnx";
const DECODER: &str = "decoder-epoch-99-avg-1-chunk-16-left-128.onnx";
const JOINER: &str = "joiner-epoch-99-avg-1-chunk-16-left-128.int8.onnx";
const VAD_MODEL: &str = "silero_vad.onnx";
const VAD_RATE: i32 = 16_000;
/// Speech starts before the gate opens, so the wake model also gets this much audio from before.
const PRE_ROLL_SECONDS: f32 = 0.6;
const HANGOVER_SECONDS: f32 = 0.5;
pub const VOICE_MODEL: &str = "3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx";
/// The size of the published voice model. One from before 19 November 2026 has another size, and with it Crewdy cannot tell
/// one voice from another.
pub const VOICE_MODEL_SIZE: u64 = 29_596_979;
/// What the person reads for the voice print.
pub const SENTENCE: &str = "The quick brown fox jumps over the lazy dog, and then the team reviews the plan for next week.";
const THRESHOLDS: [f32; 8] = [0.6, 0.5, 0.4, 0.3, 0.25, 0.2, 0.15, 0.1];
const WAKE_AUDIO_SECONDS: f32 = 2.0;
/// After a near miss, a second loose hit on the same name wakes for this long, as "Hey Siri" does.
const SECOND_CHANCE_SECONDS: f32 = 6.0;
/// The last token of a name starts about this long before the name ends.
const NAME_TAIL_SECONDS: f32 = 0.1;
const QUIET_FRAME_RATIO: f32 = 0.1;
pub const VOICE_MATCH: f32 = 0.45;
/// The voice match for an answer with no wake name. It is higher, because an answer has no name in it, and the microphone
/// opens for it with no name. `answers_need_the_own_voice` in `tests/flow.rs` prints the numbers.
pub const ANSWER_MATCH: f32 = 0.5;
/// The sentence joins the voice print only when it sounds like the wake names. The limit is low, because a print of one short
/// name knows its own person less well. `a_sentence_needs_the_voice_of_the_names` in `tests/flow.rs` checks it.
pub const SENTENCE_MATCH: f32 = 0.4;

pub struct Engine {
    dir: std::path::PathBuf,
    vad: VadModelConfig,
    bpe: Bpe,
    speech: OnlineRecognizer,
    voice: SpeakerEmbeddingExtractor,
    /// The model that makes the voice prints, as `voice_model` gives it.
    pub voice_model: u64,
}

#[derive(Debug, PartialEq)]
pub enum Event {
    Woke(String),
    Prompt {
        bot: String,
        text: String,
        voice: f32,
    },
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot = |x: &[f32], y: &[f32]| x.iter().zip(y).map(|(p, q)| p * q).sum::<f32>();
    dot(a, b) / (dot(a, a).sqrt() * dot(b, b).sqrt()).max(f32::EPSILON)
}

/// Removes silence, because silence pulls every voice print toward the same point.
fn loud_frames(rate: i32, samples: &[f32]) -> Vec<f32> {
    let frames = samples.chunks(rate as usize / 50);
    let energy = |frame: &[f32]| frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32;
    let peak = frames.clone().map(energy).fold(0.0, f32::max);
    frames
        .filter(|f| energy(f) >= peak * QUIET_FRAME_RATIO * QUIET_FRAME_RATIO)
        .flatten()
        .copied()
        .collect()
}

/// The size of the voice model, which tells one version from another. 0 when it is not here.
pub fn voice_model(models: &Path) -> u64 {
    models.join(VOICE_MODEL).metadata().map_or(0, |file| file.len())
}

fn model_path(dir: &Path, name: &str) -> Option<String> {
    Some(dir.join(name).to_string_lossy().into_owned())
}

impl Engine {
    pub fn models_installed(models: &Path) -> bool {
        [SPEECH_MODEL, VAD_MODEL, VOICE_MODEL]
            .iter()
            .all(|name| models.join(name).exists())
    }

    pub fn load(models: &Path) -> Result<Self> {
        let dir = models.join(SPEECH_MODEL);
        let mut config = OnlineRecognizerConfig::default();
        config.model_config.transducer.encoder = model_path(&dir, ENCODER);
        config.model_config.transducer.decoder = model_path(&dir, DECODER);
        config.model_config.transducer.joiner = model_path(&dir, JOINER);
        config.model_config.tokens = model_path(&dir, "tokens.txt");
        config.enable_endpoint = true;
        config.rule1_min_trailing_silence = 3.0;
        config.rule2_min_trailing_silence = 1.5;
        config.rule3_min_utterance_length = 30.0;
        let vad = VadModelConfig {
            silero_vad: SileroVadModelConfig {
                model: model_path(models, VAD_MODEL),
                threshold: 0.5,
                min_silence_duration: 0.3,
                min_speech_duration: 0.1,
                window_size: 512,
                max_speech_duration: 5.0,
            },
            sample_rate: VAD_RATE,
            num_threads: 1,
            ..Default::default()
        };
        let voice_model = voice_model(models);
        let voice = SpeakerEmbeddingExtractorConfig {
            model: model_path(models, VOICE_MODEL),
            ..Default::default()
        };
        Ok(Self {
            bpe: Bpe::load(&dir.join("bpe.model"))?,
            speech: OnlineRecognizer::create(&config).ok_or("cannot load the speech model")?,
            voice: SpeakerEmbeddingExtractor::create(&voice)
                .ok_or("cannot load the voice model")?,
            voice_model,
            dir,
            vad,
        })
    }

    fn keywords(&self, words: &[Word], threshold: impl Fn(f32) -> f32) -> Result<Vec<String>> {
        words
            .iter()
            .map(|w| {
                Ok(format!(
                    "{} #{} @{}",
                    self.bpe.encode(&w.name)?,
                    threshold(w.threshold),
                    w.name.replace(' ', "_")
                ))
            })
            .collect()
    }

    fn spotter(&self, words: &[Word]) -> Result<KeywordSpotter> {
        let lines = self.keywords(words, |t| t)?;
        let mut config = KeywordSpotterConfig::default();
        let dir = &self.dir;
        config.model_config.transducer.encoder = model_path(dir, ENCODER);
        config.model_config.transducer.decoder = model_path(dir, DECODER);
        config.model_config.transducer.joiner = model_path(dir, JOINER);
        config.model_config.tokens = model_path(dir, "tokens.txt");
        config.keywords_buf = Some(lines.join("\n") + "\n");
        KeywordSpotter::create(&config).ok_or_else(|| "cannot load the wake word model".into())
    }

    pub fn embedding(&self, rate: i32, samples: &[f32]) -> Result<Vec<f32>> {
        let stream = self
            .voice
            .create_stream()
            .ok_or("cannot start voice match")?;
        stream.accept_waveform(rate, &loud_frames(rate, samples));
        stream.input_finished();
        if !self.voice.is_ready(&stream) {
            return Err("speech is too short for voice match".into());
        }
        self.voice
            .compute(&stream)
            .ok_or_else(|| "voice match failed".into())
    }

    /// The words in a finished recording, as the model writes them.
    pub fn hear(&self, rate: i32, audio: &[f32]) -> String {
        let stream = self.speech.create_stream();
        stream.accept_waveform(rate, &vec![0.0; rate as usize / 2]);
        stream.accept_waveform(rate, audio);
        stream.accept_waveform(rate, &vec![0.0; rate as usize]);
        stream.input_finished();
        while self.speech.is_ready(&stream) {
            self.speech.decode(&stream);
        }
        self.speech.get_result(&stream).map_or(String::new(), |result| result.text)
    }

    /// The voice print of a person who read `SENTENCE`. Without the words, the print would come from the room.
    pub fn read_sentence(&self, rate: i32, audio: &[f32]) -> Result<Vec<f32>> {
        let heard = self.hear(rate, audio).to_lowercase();
        let wanted = SENTENCE.split(|c: char| !c.is_alphabetic()).filter(|word| !word.is_empty());
        let (all, found) = wanted.fold((0, 0), |(all, found), word| {
            (all + 1, found + usize::from(heard.split_whitespace().any(|heard| heard == word.to_lowercase())))
        });
        if found * 2 < all {
            return Err("Crewdy did not hear the sentence. Read it again after the tone.".into());
        }
        self.embedding(rate, audio)
    }

    /// Picks one step below the strictest limit that hears all takes but one, so a tired voice still passes.
    /// One late or quiet take is common with a live microphone, and it must not fail a good name.
    pub fn enroll(&self, name: &str, takes: &[Vec<f32>], rate: i32) -> Result<Word> {
        let name = name.trim().to_uppercase();
        let needed = takes.len().saturating_sub(1).max(1);
        let heard_enough = |threshold| -> Result<bool> {
            let spotter = self.spotter(&[Word {
                name: name.clone(),
                threshold,
            }])?;
            let heard = takes.iter().filter(|take| {
                let stream = spotter.create_stream();
                // A live microphone always has audio before the name, and this model needs that.
                stream.accept_waveform(rate, &vec![0.0; rate as usize / 2]);
                stream.accept_waveform(rate, take);
                stream.accept_waveform(rate, &vec![0.0; rate as usize * 2]);
                stream.input_finished();
                let mut heard = false;
                while spotter.is_ready(&stream) {
                    spotter.decode(&stream);
                    heard |= spotter
                        .get_result(&stream)
                        .is_some_and(|r| !r.keyword.is_empty());
                }
                heard
            });
            Ok(heard.count() >= needed)
        };
        let mut strictest = None;
        for (index, threshold) in THRESHOLDS.into_iter().enumerate() {
            if heard_enough(threshold)? {
                strictest = Some(index);
                break;
            }
        }
        let index = strictest.ok_or(format!(
            "could not hear \"{name}\" in {needed} of {} takes: try again, or choose another name",
            takes.len()
        ))?;
        let threshold = THRESHOLDS[(index + 1).min(THRESHOLDS.len() - 1)];
        Ok(Word { name, threshold })
    }
}

/// One step below a word's own limit, so near misses show up as candidates.
fn loose(threshold: f32) -> f32 {
    THRESHOLDS
        .into_iter()
        .find(|&t| t < threshold)
        .unwrap_or(threshold / 2.0)
}

struct Active {
    bot: String,
    stream: OnlineStream,
    audio: Vec<f32>,
    prompt_start: f32,
}

/// Tells speech from silence and noise, so the wake model runs only while someone talks.
struct Gate {
    vad: VoiceActivityDetector,
    resampler: Option<LinearResampler>,
}

impl Gate {
    fn new(engine: &Engine, rate: i32) -> Result<Self> {
        Ok(Self {
            vad: VoiceActivityDetector::create(&engine.vad, 10.0)
                .ok_or("cannot load the voice activity model")?,
            resampler: if rate == VAD_RATE {
                None
            } else {
                Some(
                    LinearResampler::create(rate, VAD_RATE)
                        .ok_or("cannot resample the microphone")?,
                )
            },
        })
    }

    fn hears_speech(&self, samples: &[f32]) -> bool {
        match &self.resampler {
            Some(resampler) => self
                .vad
                .accept_waveform(&resampler.resample(samples, false)),
            None => self.vad.accept_waveform(samples),
        }
        // Only the live state matters, so finished speech segments go at once.
        while !self.vad.is_empty() {
            self.vad.pop();
        }
        self.vad.detected()
    }
}

/// Keeps audio only in memory, and only the wake word moment and the prompt.
pub struct Listener<'a> {
    engine: &'a Engine,
    rate: i32,
    voice: Vec<f32>,
    gate: Gate,
    /// The spotter holds each word's own limit. The live stream uses the loose limits from the string.
    spotter: Option<(KeywordSpotter, String)>,
    /// The name of a near miss, and the samples left in which a loose hit on it wakes.
    second_chance: Option<(String, usize)>,
    /// Exists only while the gate is open, with the count of samples it got.
    wake: Option<(OnlineStream, usize)>,
    quiet: usize,
    recent: VecDeque<f32>,
    /// What the gate said about the sound that comes next to `push`.
    heard: Option<bool>,
    active: Option<Active>,
}

impl<'a> Listener<'a> {
    pub fn new(engine: &'a Engine, rate: i32) -> Result<Self> {
        Ok(Self {
            engine,
            rate,
            voice: Vec::new(),
            gate: Gate::new(engine, rate)?,
            spotter: None,
            second_chance: None,
            wake: None,
            quiet: 0,
            recent: VecDeque::new(),
            heard: None,
            active: None,
        })
    }

    pub fn set_profile(&mut self, words: &[Word], voice: Vec<f32>) -> Result<()> {
        self.voice = voice;
        self.wake = None;
        self.second_chance = None;
        self.spotter = if words.is_empty() {
            None
        } else {
            let loose = self.engine.keywords(words, loose)?.join("/");
            Some((self.engine.spotter(words)?, loose))
        };
        Ok(())
    }

    /// Drops the audio heard so far but the last seconds, for a time when the microphone must not count, such as
    /// Crewdy's own voice.
    pub fn forget(&mut self, keep: f32) {
        self.wake = None;
        self.second_chance = None;
        self.heard = None;
        let keep = (self.rate as f32 * keep) as usize;
        self.recent.drain(..self.recent.len().saturating_sub(keep));
    }

    /// Runs the recent audio again with each word's own limit.
    fn confirms(&self, spotter: &KeywordSpotter, keyword: &str) -> bool {
        let stream = spotter.create_stream();
        let audio: Vec<f32> = self.recent.iter().copied().collect();
        stream.accept_waveform(self.rate, &audio);
        stream.accept_waveform(self.rate, &vec![0.0; self.rate as usize / 2]);
        stream.input_finished();
        let mut heard = false;
        while spotter.is_ready(&stream) {
            spotter.decode(&stream);
            heard |= spotter
                .get_result(&stream)
                .is_some_and(|r| r.keyword == keyword);
        }
        heard
    }

    /// Takes sound that no wake name counts in, and tells whether someone speaks.
    pub fn hears_speech(&mut self, samples: &[f32]) -> bool {
        self.remember(samples);
        self.heard = Some(self.gate.hears_speech(samples));
        self.heard == Some(true)
    }

    fn remember(&mut self, samples: &[f32]) {
        self.recent.extend(samples);
        let keep = (self.rate as f32 * WAKE_AUDIO_SECONDS) as usize;
        self.recent.drain(..self.recent.len().saturating_sub(keep));
    }

    /// Starts a prompt for this bot, as if its wake word was heard `lead` seconds ago.
    pub fn start(&mut self, bot: &str, lead: f32) {
        let stream = self.engine.speech.create_stream();
        let audio: Vec<f32> = self.recent.drain(..).collect();
        stream.accept_waveform(self.rate, &audio);
        let prompt_start = (audio.len() as f32 / self.rate as f32 - lead).max(0.0);
        self.heard = None;
        self.wake = None;
        self.active = Some(Active {
            bot: bot.to_string(),
            stream,
            audio,
            prompt_start,
        });
    }

    pub fn is_listening(&self) -> bool {
        self.active.is_some()
    }

    pub fn push(&mut self, samples: &[f32]) -> Result<Option<Event>> {
        if let Some(active) = &mut self.active {
            let speech = &self.engine.speech;
            active.audio.extend_from_slice(samples);
            active.stream.accept_waveform(self.rate, samples);
            while speech.is_ready(&active.stream) {
                speech.decode(&active.stream);
            }
            if !speech.is_endpoint(&active.stream) {
                return Ok(None);
            }
            let active = self.active.take().expect("checked above");
            let text = speech
                .get_result(&active.stream)
                .map_or(String::new(), |r| {
                    let times = r.timestamps.unwrap_or_default();
                    let after_wake = r
                        .tokens
                        .iter()
                        .zip(times)
                        .filter(|(_, time)| *time >= active.prompt_start);
                    after_wake
                        .map(|(token, _)| token.as_str())
                        .collect::<String>()
                        .trim()
                        .to_string()
                });
            // Speech that is too short to know the voice is no match. It must not end the loop that listens.
            let voice = self
                .engine
                .embedding(self.rate, &active.audio)
                .map_or(0.0, |heard| cosine(&heard, &self.voice));
            return Ok(Some(Event::Prompt {
                bot: active.bot,
                text,
                voice,
            }));
        }

        // The gate must hear each piece of sound once.
        let speaking = match self.heard.take() {
            Some(speaking) => speaking,
            None => {
                self.remember(samples);
                self.gate.hears_speech(samples)
            }
        };
        if let Some((_, left)) = &mut self.second_chance {
            *left = left.saturating_sub(samples.len());
        }
        self.second_chance.take_if(|(_, left)| *left == 0);
        let Some((spotter, loose)) = &self.spotter else {
            return Ok(None);
        };
        self.quiet = if speaking {
            0
        } else {
            self.quiet + samples.len()
        };
        match &mut self.wake {
            None if !speaking => return Ok(None),
            None => {
                let stream = spotter.create_stream_with_keywords(loose);
                let pre_roll = (self.rate as f32 * PRE_ROLL_SECONDS) as usize;
                let skip = self.recent.len().saturating_sub(pre_roll);
                let lead: Vec<f32> = self.recent.iter().skip(skip).copied().collect();
                stream.accept_waveform(self.rate, &lead);
                self.wake = Some((stream, lead.len()));
            }
            Some(_) if self.quiet > (self.rate as f32 * HANGOVER_SECONDS) as usize => {
                self.wake = None;
                return Ok(None);
            }
            Some((stream, fed)) => {
                stream.accept_waveform(self.rate, samples);
                *fed += samples.len();
            }
        }
        let Some((stream, fed)) = &self.wake else {
            return Ok(None);
        };
        let fed = *fed;
        while spotter.is_ready(stream) {
            spotter.decode(stream);
            let Some(hit) = spotter.get_result(stream).filter(|r| !r.keyword.is_empty()) else {
                continue;
            };
            spotter.reset(stream);
            let again = self
                .second_chance
                .as_ref()
                .is_some_and(|(name, _)| *name == hit.keyword);
            if !again && !self.confirms(spotter, &hit.keyword) {
                let window = (self.rate as f32 * SECOND_CHANCE_SECONDS) as usize;
                self.second_chance = Some((hit.keyword, window));
                continue;
            }
            self.second_chance = None;
            self.wake = None;
            let bot = hit.keyword.replace('_', " ");
            let name_end = hit.timestamps.last().copied().unwrap_or(0.0) + NAME_TAIL_SECONDS;
            let since_name = (fed as f32 / self.rate as f32 - name_end).max(0.0);
            let audio: Vec<f32> = self.recent.drain(..).collect();
            // The model needs a run-in, or it drops the first words of the prompt.
            let stream = self.engine.speech.create_stream();
            stream.accept_waveform(self.rate, &audio);
            let prompt_start = audio.len() as f32 / self.rate as f32 - since_name;
            self.active = Some(Active {
                bot: bot.clone(),
                stream,
                audio,
                prompt_start,
            });
            return Ok(Some(Event::Woke(bot)));
        }
        Ok(None)
    }
}
