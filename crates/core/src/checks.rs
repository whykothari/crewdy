//! The Setup checklist and the Usage page. Each line comes from a real check, and each number from the provider.

use crate::api::Crewdy;
use crate::history::cut;
use crate::redact::redact;
use crate::speech::{Engine, VOICE_MODEL_SIZE, voice_model};
use crate::state::{State, now};
use crate::{Result, apps, browser, harness, models_dir, platform, settings, state_path};
use crewdy_protocol::{Check, Harness, Usage};

const READY: &str = "ready";
/// The person must do something.
const NEEDS: &str = "needs";
/// It works without this.
const OPTIONAL: &str = "optional";
const DETAIL_LIMIT: usize = 300;

fn line(id: &str, name: &str, status: &str, detail: &str, fix: &str) -> Check {
    Check { id: id.into(), name: name.into(), status: status.into(), detail: cut(&redact(detail), DETAIL_LIMIT), fix: fix.into() }
}

/// One line for each agent. An agent that is not on this computer counts only when no other one is ready.
fn agent_lines(agents: &[Harness]) -> Vec<Check> {
    let any = agents.iter().any(|agent| agent.status == harness::READY);
    let mut lines: Vec<Check> = agents
        .iter()
        .map(|agent| {
            let id = format!("agent:{}", agent.id);
            match agent.status.as_str() {
                harness::READY => line(&id, &agent.name, READY, &format!("Signed in. {}", agent.version), ""),
                harness::SIGNED_OUT => line(&id, &agent.name, NEEDS, if ["", "Not logged in"].contains(&agent.problem.as_str()) { "Signed out" } else { &agent.problem }, &agent.fix),
                _ => line(&id, &agent.name, if any { OPTIONAL } else { NEEDS }, "Not installed", &agent.fix),
            }
        })
        .collect();
    lines.sort_by_key(|line| line.status != READY);
    lines
}

/// Whether git runs. macOS has a git that only opens an install window, so this asks for the developer tools first.
fn git_line() -> Check {
    let fix = if cfg!(target_os = "macos") { "Run xcode-select --install in a terminal." } else { "Install git with your package manager." };
    let runs = |program: &std::path::Path, arg: &str| platform::command(program).arg(arg).output().ok().filter(|output| output.status.success());
    let found = harness::find_program("git")
        .filter(|path| !path.starts_with("/usr/bin") || !cfg!(target_os = "macos") || runs("/usr/bin/xcode-select".as_ref(), "-p").is_some())
        .and_then(|path| runs(&path, "--version"));
    match found {
        Some(output) => line("git", "Git", READY, String::from_utf8_lossy(&output.stdout).trim(), ""),
        None => line("git", "Git", OPTIONAL, "App sources need it", fix),
    }
}

/// How well Crewdy knows the voice of the person. Nothing before the first wake name.
fn voice_line(state: &State, model: u64) -> Option<Check> {
    if model != VOICE_MODEL_SIZE {
        return Some(line("voice-model", "Voice match", NEEDS, "The voice model on this computer is old. With it, voice match is weak: other people can talk to your bots.", ""));
    }
    let nothing = state.words.is_empty() && state.voice.is_empty() && state.sentence.is_empty();
    (!nothing).then(|| {
        if !state.knows_voice(model) {
            line("voice", "Voice match", NEEDS, "Your recordings come from another voice model, so Crewdy does not know your voice", "Teach the wake name of a bot again on its page.")
        } else if state.sentence.is_empty() {
            line("sentence", "Voice match", OPTIONAL, "Crewdy knows your voice only from the wake names. Read one sentence aloud, and it knows you better.", "")
        } else {
            line("voice", "Voice match", READY, "Crewdy knows your voice from the wake names and one sentence", "")
        }
    })
}

impl Crewdy {
    /// Checks everything that Crewdy needs, with the real thing each time. It is slow.
    pub(crate) fn run_checks(&'static self) -> Result<Vec<Check>> {
        let (agents, microphone, git) = std::thread::scope(|scope| {
            let (agents, git) = (scope.spawn(|| self.check_harnesses()), scope.spawn(git_line));
            let microphone = self.host.check_microphone();
            (agents.join().unwrap_or_default(), microphone, git.join().ok())
        });
        let mut lines = agent_lines(&agents);
        lines.push(match microphone {
            Ok(()) => line("microphone", "Microphone", READY, "Crewdy hears it", ""),
            Err(error) => {
                let fix = if cfg!(target_os = "macos") { "Open System Settings, Privacy & Security, Microphone, and turn on Crewdy." } else { "Check the sound input in your system settings." };
                line("microphone", "Microphone", NEEDS, &error.to_string(), fix)
            }
        });
        let state = State::load(&state_path())?;
        let installed = Engine::models_installed(&models_dir());
        lines.push(if installed {
            line("models", "Speech models", READY, "On this computer", "")
        } else {
            line("models", "Speech models", NEEDS, "Crewdy cannot hear wake names without them", "Run crewdy fetch-models in a terminal.")
        });
        lines.extend(voice_line(&state, voice_model(&models_dir())).filter(|_| installed));
        lines.push(if self.voices().is_empty() {
            line("speech", "Reply voice", OPTIONAL, "Crewdy found no voice", "Install Speech Dispatcher (spd-say) with your package manager.")
        } else {
            line("speech", "Reply voice", READY, "Crewdy can read replies aloud", "")
        });
        if platform::is_gnome() {
            lines.push(line("tray", "Tray icon", OPTIONAL, "GNOME shows tray icons only with an extension", "Install the AppIndicator extension."));
        }
        lines.push(match browser::installed() {
            Some((name, _)) => line("browser", "Browser for bots", READY, &format!("{name}, with a profile of its own for each bot"), ""),
            None => line("browser", "Browser for bots", OPTIONAL, "Bots cannot open pages without one", browser::INSTALL),
        });
        if self.host.has_desk() && !settings::load().hold_key.is_empty() {
            lines.push(if self.host.can_type() {
                line("typing", "Typing by voice", READY, "Crewdy can type in other apps", "")
            } else {
                line("typing", "Typing by voice", NEEDS, "Crewdy may not type in other apps, so it copies your words", "Open Settings, Desktop, and allow it.")
            });
        }
        lines.extend(git);
        for entry in apps::list(&self.db)? {
            let app = entry.app;
            let id = format!("app:{}", app.id);
            lines.push(match app.state.as_str() {
                "connected" => line(&id, &app.name, READY, &format!("{} tools", app.tools.len()), ""),
                _ => line(&id, &app.name, NEEDS, if app.problem.is_empty() { "Not connected" } else { &app.problem }, "Open Connect apps."),
            });
        }
        for bot in state.sidebar_order() {
            let agent = agents.iter().find(|agent| agent.id == bot.harness);
            let id = format!("bot:{}", bot.id);
            lines.push(if agent.is_none_or(|agent| agent.status != harness::READY) {
                line(&id, &bot.name, NEEDS, "Its agent is not ready", "Pick another agent on its page, or fix the agent above.")
            } else if !state.has_word(&bot.name) {
                line(&id, &bot.name, OPTIONAL, "It answers typed prompts, and has no wake name yet", "Teach the wake name on its page.")
            } else {
                line(&id, &bot.name, READY, "Ready for typed and spoken prompts", "")
            });
        }
        Ok(lines)
    }

    /// The plan of each agent that is signed in. Agents run at the same time.
    pub(crate) fn usage(&self) -> Vec<Usage> {
        // A test must not ask the real agents for the plan of the person, unless a bot of the test uses them.
        let bots = State::load(&state_path()).unwrap_or_default().bots;
        let used = |agent: &Harness| !harness::testing() || bots.iter().any(|bot| bot.harness == agent.id);
        // The page can ask before the first check of the agents ends.
        let mut known = self.agents();
        if known.iter().any(|agent| agent.status == harness::UNKNOWN) {
            known = self.check_harnesses();
        }
        let ready = known.into_iter().filter(|agent| agent.status == harness::READY && used(agent));
        let agents: Vec<_> = ready.filter_map(|agent| harness::find(&agent.id)).collect();
        std::thread::scope(|scope| {
            let runs: Vec<_> = agents.iter().map(|agent| (agent, scope.spawn(|| agent.usage()))).collect();
            runs.into_iter()
                .map(|(agent, run)| {
                    let found = run.join().unwrap_or_else(|_| Err("The check stopped with an error".into()));
                    let usage = match found {
                        Ok(usage) => usage.unwrap_or_default(),
                        Err(halt) => Usage { problem: cut(&redact(&halt.reason()), DETAIL_LIMIT), ..Usage::default() },
                    };
                    Usage { id: agent.id().into(), name: agent.name().into(), checked: now(), ..usage }
                })
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checklist_says_how_well_crewdy_knows_the_voice() {
        let mut state = State::default();
        let of = |state: &State, model| voice_line(state, model).map(|line| (line.id, line.status));
        let line = |id: &str, status: &str| Some((id.to_string(), status.to_string()));
        assert_eq!(of(&state, VOICE_MODEL_SIZE), None);
        assert_eq!(of(&state, VOICE_MODEL_SIZE - 1), line("voice-model", NEEDS));
        state.voice = vec![1.0];
        assert_eq!(of(&state, VOICE_MODEL_SIZE), line("sentence", OPTIONAL));
        state.set_sentence(vec![1.0], VOICE_MODEL_SIZE).unwrap();
        assert_eq!(of(&state, VOICE_MODEL_SIZE), line("voice", READY));
        state.voice_model = 1;
        assert_eq!(of(&state, VOICE_MODEL_SIZE), line("voice", NEEDS));
    }

    fn agent(id: &str, status: &str, problem: &str) -> Harness {
        Harness { id: id.into(), name: id.into(), status: status.into(), problem: problem.into(), ..Harness::default() }
    }

    #[test]
    fn a_signed_out_agent_shows_its_own_words_and_no_key() {
        let key = format!("ghp_{}", "a1B2".repeat(9));
        let lines = agent_lines(&[agent("codex", harness::SIGNED_OUT, &format!("Not logged in: {key}")), agent("claude", harness::READY, ""), agent("agy", harness::MISSING, "")]);
        assert_eq!(lines.iter().map(|line| line.status.as_str()).collect::<Vec<_>>(), [READY, NEEDS, OPTIONAL]);
        assert!(lines[1].detail.starts_with("Not logged in: ") && !lines[1].detail.contains(&key));
    }

    #[test]
    fn one_agent_must_be_there() {
        let lines = agent_lines(&[agent("claude", harness::MISSING, ""), agent("codex", harness::MISSING, "")]);
        assert!(lines.iter().all(|line| line.status == NEEDS));
    }
}
