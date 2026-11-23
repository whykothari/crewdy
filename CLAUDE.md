# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

Crewdy is a Tauri 2 desktop app for macOS and Linux. The user builds a crew of their own bots and talks to them by voice. Crewdy owns each bot (name, wake word, avatar, voice, chat). A harness does the bot's work. The plan (issue 1) is harnesses for Claude Code, Codex, and Grok Build, which run on the user's own plan. Today the only harness is `harness::Stub`, which sends a fixed reply.

Crewdy once imported Dot and Grok Bot through an MCP bridge, a cloudflared tunnel, a setup page, and Supabase accounts. All of that is gone. Git history has it. The app was named Crew and Intercom before. `crewdy_core::move_old_data` moves the old data folder and renames `alias-icons/` to `avatars/`. `state::StoredBot` reads old bots: `alias_name` becomes the name, and `alias_icon` becomes the avatar.

The README has the user setup steps, the prompt flow, the data files, and the model licences.

## Commands

The README has the setup, build, run, and test commands. The flow tests and the app need the models from `./scripts/fetch-models.sh`. Use `./scripts/build-app.sh` to test the microphone on macOS, because macOS shows the microphone prompt only for a bundled, signed app.

```bash
cargo test --workspace --lib --bins     # unit tests of all crates
cargo test -p crewdy-core --test flow   # speech flow, real models, needs macOS `say` outside the sandbox
cargo clippy --all-targets
cargo run -p crewdy                     # run the app
cargo run -p crewdy -- add <name>       # teach a wake word from the CLI
./scripts/test-ui.sh                    # window tests in Chromium and WebKit
```

The Claude Code sandbox makes `say` write empty audio, and the flow test caches its audio in `$TMPDIR`. After a sandboxed run, delete the small `*.wav` files in `$TMPDIR` before you run the flow test again outside the sandbox.

## Architecture

One Cargo workspace and one web frontend. Dependencies point one way: app → core → protocol.

- `crates/protocol` (`crewdy-protocol`): serde types only, with no logic or I/O. `View`, `BotView`, `Harness`, `Exchange`, `Settings`, `About`, and the event names `CHANGED`, `TRAINING`, `MENU`. This is the contract with the frontend. JSON field names are the Rust field names.
- `crates/core` (`crewdy-core`): everything with no window. It must not depend on Tauri.
  - `state`: `state.json`. Bots, wake words, voice print, primary bot, sidebar flags. Code loads it from disk at each use and saves it after each change, because the app and the `add` command share it. There is no copy in memory.
  - `history`: `history.json`, up to 200 exchanges for each bot.
  - `harness`: the `Harness` trait, `Stub`, `find`, and `list`. A new harness is one more entry in `ALL`.
  - `speech`: `Listener` (Silero VAD gate, then the sherpa-onnx keyword spotter, then streaming speech-to-text, then voice match) and `Engine::enroll`.
  - `bpe`: turns a typed name into the BPE tokens that the zipformer keyword model knows, so wake words need no training data.
  - `platform`: what differs on macOS and Linux. Tones, speech (`say` or `spd-say`), voices, launch at login, opening links, and the microphone (`open_mic`, `mic_rate`).
  - `settings`: load, check, and save `settings.json`.
- `crates/app` (`crewdy`, the binary): the Tauri shell. Commands, the tray menu, the macOS menu, and the `listen` thread for the microphone. Keep it thin: a command checks input, calls core, and emits `CHANGED`. `deliver` sends a prompt to the bot's harness on a new thread, and `answered` saves, shows, and speaks the reply.
- `frontend/src`: plain HTML, CSS, and JavaScript with no build step and no framework. Tauri serves it as `frontendDist`, with `withGlobalTauri` on. `app.js` calls the commands with `invoke` and redraws on the `changed` event.
- `frontend/tests`: Playwright tests with a fake Tauri bridge in `mock.js`. Tauri does not serve this folder.

A bot `id` never changes, so a rename keeps the chat and the avatar. A new install starts with no bots, and the UI shows a welcome page.

## Rules

- A new command must go in the `generate_handler!` list in `crates/app/src/main.rs`, and its types in `crates/protocol` when the frontend reads them. The frontend can call nothing else.
- The CSP in `crates/app/tauri.conf.json` blocks inline scripts and inline styles, so keep all code in the `.js` and `.css` files.
- Put logic in `crates/core`, with a unit test. Do not add Tauri, network, or UI code to core.
- Do not add a network listener. A future server for the phone app (issue 35) needs its own sign-in first.

## Repo notes

- `decisions.tsv` is the decision log, and `tmp/` holds scratch scripts. `.git/info/exclude` keeps both out of git.
- `gen/` folders hold Tauri schemas that the build makes. `.gitignore` has them.
- `docs/issues/` holds the issue card images. `docs/mascot/` holds the mascot previews for issue 10. The mascot source art is in `../assets/mascot`, outside this repo.
