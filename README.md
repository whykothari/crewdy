# Crewdy

A desktop app for macOS and Linux where you build your own crew of bots and talk to them by voice. Say the name of a bot, then a prompt. Crewdy writes the prompt as text, sends it to the bot's harness, shows the reply, and reads it aloud.

Crewdy owns each bot: its name, wake word, avatar, voice, and chat. A harness does the bot's work. The plan is to run bots on the agents that you already pay for: Claude Code, Codex, and Grok Build. For now the only harness is a stub that sends a fixed reply, so the app works end to end with no agent.

Wake words, speech-to-text, and voice match run on the computer. Audio stays in memory and is never saved.

## Layout

The repo is one Cargo workspace and one web frontend.

| Folder | What it is | Depends on |
| --- | --- | --- |
| `crates/protocol` | The serde types that the backend and the frontend send to each other. No logic. | serde |
| `crates/core` | Crewdy without a window: bots, chat history, harnesses, wake words, speech, sounds, and every command (`api`). No Tauri. | protocol |
| `crates/server` | One WebSocket on 127.0.0.1 with a token, for the window, a browser, and tests. | core, protocol |
| `crates/app` | The Tauri desktop app: window, tray, menu, microphone thread. Also `crewdy serve --test`. | core, server, protocol, tauri |
| `frontend/src` | The window: plain HTML, CSS, and JavaScript, with no build step and no framework. | the commands of `crates/core/src/api.rs` |
| `frontend/tests` | Playwright tests of the window: with a fake bridge, and with the real core. | |

The window and a browser send every command over the same WebSocket. The server listens on 127.0.0.1 only, makes a new token at each start, and refuses another Host or Origin, so other computers and other web pages cannot use it. The CSP in `crates/app/tauri.conf.json` blocks inline and remote scripts.

## Open the page in a browser

This starts the server with a temp data folder and the stub harness, with no window and no sound. It prints an address with a one-time token. Open it in Chrome to use the real core with DevTools.

```bash
cargo run -p crewdy -- serve --test
```

To see each request of the app itself in the terminal:

```bash
CREWDY_LOG=1 cargo run -p crewdy
```

## How one prompt moves

1. A small voice detector checks the microphone. The wake word model runs only while someone talks, so a quiet room costs almost no CPU.
2. The wake word model hears the name of a bot and checks it again on the last 2 seconds of audio. A near miss gives the same name a second chance for 6 seconds. While Crewdy reads a reply aloud, and for 0.5 seconds after, it ignores the microphone, so a reply that says a bot name cannot wake that bot.
3. The speech model writes the prompt. It stops after 1.5 seconds of silence.
4. Voice match compares the wake word and the prompt with your voice print. Another voice gets no send.
5. A prompt that ends with "cancel" is not sent.
6. Crewdy sends the prompt to the bot's harness on its own thread.
7. Crewdy saves the reply, shows it, and reads it aloud.

A prompt typed in the chat starts at step 6.

## Set up on macOS

```bash
./scripts/fetch-models.sh
```

```bash
./scripts/build-app.sh
```

```bash
open target/Crewdy.app
```

Allow the microphone when macOS asks. macOS shows the prompt only for a bundled, signed app. The build script signs Crewdy with your Apple Development or Developer ID certificate, so macOS asks only once. Without a certificate, it signs ad hoc and macOS asks again after each build.

For a quick run without the microphone prompt:

```bash
cargo run -p crewdy
```

## Set up on Linux

The target is Ubuntu 24.04 or newer with GNOME. Install the build libraries and `speech-dispatcher`, which gives the `spd-say` voice.

```bash
sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libasound2-dev libxdo-dev libssl-dev pkg-config build-essential speech-dispatcher
```

```bash
./scripts/fetch-models.sh
```

```bash
cargo run --release -p crewdy --features tauri/custom-protocol
```

The data folder is `~/.local/share/crewdy`. Linux has no microphone prompt.

## Bots

Add Bot asks for a name and a harness. A name has 2 to 20 English letters or spaces, and two bots cannot share a name. Crewdy then asks you to teach the wake name: say the name after each tone, 5 times. The takes also update your voice print. Crewdy saves the name only after it hears it in at least 4 of the 5 takes.

To teach a wake word from the command line:

```bash
cargo run -p crewdy -- add Nova
```

## Data

All data is in the data folder: `~/Library/Application Support/Crewdy` on macOS.

| File | What it holds |
| --- | --- |
| `state.json` | Bots, wake words, voice print, primary bot, sidebar flags. |
| `history.json` | The prompts and replies of each bot, up to 200 for each bot. |
| `settings.json` | App settings. |
| `avatars/<id>.png` | Bot avatars, 256 px. |
| `models/` | The speech models from `fetch-models.sh`. |

## Test

Unit tests of all crates:

```bash
cargo test --workspace --lib --bins
```

The speech flow tests use the real models and speech from the macOS `say` command. The Claude Code sandbox stops `say` from making audio, so run them outside it.

```bash
cargo test -p crewdy-core --test flow
```

This test prints the CPU cost of the wake word step for 30 seconds of room noise and 30 seconds of talk.

```bash
cargo test --release -p crewdy-core --test flow wake_listening_cost -- --ignored --nocapture
```

The window tests open `frontend/src` in Chromium and WebKit two ways: with a fake bridge (`frontend/tests/mock.js`), and against the real core with `crewdy serve --test` (`frontend/tests/server.test.mjs`). They also check the speed and memory of the page. They need Node.js 22 or newer and get Playwright with `npx`.

```bash
./scripts/test-ui.sh
```

This runs every layer and writes one report page with the result, time, log, and screenshots of each layer: `target/test-report/index.html`. It does not run the speech tests.

```bash
./scripts/test-all.sh
```

This check builds the app and its tests on Debian in Docker, to find Linux build errors from a Mac. It needs a running Docker engine.

```bash
./scripts/check-linux.sh
```

## Fonts

Crewdy ships Inter 4.1 (`frontend/src/fonts/InterVariable.woff2`) under the SIL Open Font License 1.1, in `frontend/src/fonts/Inter-LICENSE.txt`. macOS uses SF Pro. Linux uses Inter.

## Models

| Job | Model | Licence |
| --- | --- | --- |
| Wake words and speech-to-text | sherpa-onnx-streaming-zipformer-en-2023-06-26 | Apache 2.0, trained on LibriSpeech (CC BY) |
| Voice detection | silero_vad (Silero VAD v4) | MIT |
| Voice match | 3dspeaker_speech_campplus_sv_en_voxceleb_16k | See the 3D-Speaker project |

## Licence

Crewdy is under the Apache License 2.0, in `LICENSE`. The fonts and models above keep their own licences.
