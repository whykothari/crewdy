# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

Crewdy is a Tauri 2 desktop app for macOS and Linux. It wakes on the spoken name of an assistant, writes the prompt as text, and sends it to that assistant (Dot or Grok Bot). Then it shows the reply and reads it aloud. The repo was a Swift app named Intercom before, and the Rust crate replaced it.

The app was named Crew before Crewdy. `crewdy::move_old_data` moves the `Crew` data folder, and `platform::secret` still reads `crew-*` secret store values. The bundle ID changed to `com.whykothari.crewdy`, so macOS asks for the microphone again once.

The README has the user setup steps, the prompt flow, and the model licences.

## Commands

The README has the setup, build, run, and test commands. The tests and the app need the models from `./scripts/fetch-models.sh`. Use `./scripts/build-app.sh` to test the microphone on macOS, because macOS shows the microphone prompt only for a bundled, signed app.

Other commands:

```bash
cargo test --test flow                  # speech flow, real models, needs macOS `say`
cargo test --test bridge                # MCP bridge with mock bots
cargo test --test flow a_new_name_works_with_no_training
cargo clippy --all-targets
cargo run -- add <name>                 # teach a wake word from the CLI
```

## Architecture

All Rust is one crate. `src/lib.rs` holds the modules that the integration tests use. `src/main.rs` is the Tauri app: the commands, the tray menu, and the threads that join the modules.

Startup in `run_app` starts these threads:

- `listen`: the microphone loop. Audio goes through `speech::Listener` (Silero VAD gate, then the sherpa-onnx keyword spotter, then streaming speech-to-text, then voice match). The result is a `speech::Event`, which `handle` turns into a send.
- `start_bridge`: binds the bridge on a random loopback port, opens a `cloudflared` quick tunnel to it, and serves `bridge::serve`. When `tunnel_url` is in `settings.json`, it binds port 47830 instead and uses that fixed address (`open_bridge`). Then it loops on the reply channel: it saves each reply to history, updates the UI, and speaks it.
- `sync_loop`: pushes the bot list to Supabase every 20 seconds when signed in.
- `setup::serve`: a separate loopback page that shows setup status. It has its own port, because the tunnel forwards all traffic on the bridge port.

The bridge (`src/bridge.rs`) is an MCP server with its own OAuth server (`/register`, `/authorize`, `/token`, and the `.well-known` metadata). A bot signs in with a pairing code from a setup prompt. Crewdy holds the prompt in `Hub` and wakes the bot: Dot gets a signed MCP event, and Grok Bot gets a routine webhook whose URL and key come from the OS secret store as `crewdy-<id>-url` and `crewdy-<id>-key` (`routine` in `main.rs`). The bot then calls the MCP tools `crewdy_next_prompt`, `crewdy_reply`, and `crewdy_introduce`. One sign-in (a `link`) can serve many bots, because a host keeps one plugin for each account. The sign-in adds the bot of its pairing code. Each other bot adds itself with its pairing code in `crewdy_introduce`. Add Bot uses `Hub::invite`: its code has no bot, stays valid for 15 minutes, and gives each bot that introduces itself a new bot ID. `Hub::pair` makes a one-use code for a bot that Crewdy has. The tools and the event take a `bot` argument, which can be left out only when the sign-in has one bot. With a fixed address, `Hub::keep_in` saves sign-ins (token hashes only), links, and event subscriptions to `bridge.json` (mode 0600) at each change, and loads them at start if the address is the same. Prompts and pairing codes stay in memory. A quick tunnel keeps nothing, because its address changes on each start. A client ID holds the client's redirect addresses, so a client that signed up before a restart can still sign in.

Wake words need no training data. `bpe.rs` turns a typed name into the BPE tokens that the zipformer keyword model knows. `Engine::enroll` uses 5 spoken takes to pick a detection threshold and to update the voice print.

Data in `crewdy::data_dir()`:

- `state.json` (`state::State`): bots, wake words, voice print, primary bot, sidebar flags. Code loads it from disk at each use and saves it after each change. There is no copy in memory.
- `history.json`: prompts and replies for each bot (`Exchange` in `main.rs`).
- `settings.json` (`settings::Settings`).
- `bridge.json`: bot sign-ins and event subscriptions, only with a fixed address. Only this user can read it.
- `requests.log`: one line for each bridge request (time, method, path, status, client IP, user agent). It holds no tokens or bodies, and it starts again at 1 MB.
- `alias-icons/<id>.png` and `host-icons/<id>`.

A bot `id` never changes, so a rename keeps the bridge connection. `bridge::DOT = "NOVA"` and `bridge::GROK = "GROK"` are the fixed IDs of the two bots from before bot import. A new install starts with no bots, and the UI shows a welcome page.

Accounts (`src/account.rs`) use Supabase Auth and REST. `CREWDY_SUPABASE_URL` and `CREWDY_SUPABASE_ANON_KEY` are read at build time with `option_env!`. `scripts/build-app.sh` loads them from `.env`, which git ignores. Do not read `.env`. A build without them has no accounts. The OAuth callback listens on `127.0.0.1:47823`. The session is in the Keychain or Secret Service under `crewdy-session`. Only the bot list syncs. Prompts and replies stay on the computer. The schema is in `supabase/migrations/`.

`src/platform.rs` holds the code that differs on macOS and Linux: sounds (generated tones), speech (`say` or `spd-say`), voices, launch at login, and the secret store.

## UI

`Resources/ui/` is plain HTML, CSS, and JavaScript with no build step and no framework. Tauri serves it as `frontendDist`, with `withGlobalTauri` on. `app.js` calls the Rust commands with `invoke` and redraws on the `changed` event. Other events are `training`, `account`, `account-error`, and `menu`. The CSP in `tauri.conf.json` blocks inline scripts and inline styles, so keep all code in the `.js` and `.css` files. A new command must also go in the `generate_handler!` list in `main.rs`.

## Repo notes

- `decisions.tsv` is the decision log, and `tmp/` holds scratch scripts. `.git/info/exclude` keeps both out of git.
- `gen/` holds Tauri schemas that the build makes. It is in `.gitignore`.
