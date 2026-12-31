# AGENTS.md

This file provides guidance to Codex and other coding agents when they work with code in this repository.

## What this is

Crewdy is a Tauri 2 desktop app for macOS and Linux. The user builds a crew of their own bots and talks to them by voice. Crewdy owns each bot (name, wake word, avatar, voice, chat). A harness does the bot's work: Claude Code, Codex, or Antigravity. Crewdy starts the program that the user installed and signed in to, so the work runs on the user's own plan. Crewdy holds no provider key and never reads a sign-in token. The window says "agent" for a harness.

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
cargo run -p crewdy -- serve --test     # the server and page in a browser, temp data, stub harness
CREWDY_LOG=1 cargo run -p crewdy        # the app, with each request in the terminal
./scripts/test-ui.sh                    # page tests in Chromium and WebKit, with mock.js and the real server
./scripts/test-all.sh                   # every layer, then the report page target/test-report/index.html
```

After a change, run `./scripts/test-all.sh` and give the founder the report page as proof. To debug the page with the real core, run `serve --test` and open the printed address in Chrome with DevTools.

A sandbox (as in Claude Code or Codex) can make `say` write empty audio, and the flow test caches its audio in `$TMPDIR`. After a sandboxed run, delete the small `*.wav` files in `$TMPDIR` before you run the flow test again outside the sandbox.

## Architecture

One Cargo workspace and one web frontend. Dependencies point one way: app → server → core → protocol.

- `crates/protocol` (`crewdy-protocol`): serde types only, with no logic or I/O. `View`, `BotView`, `Harness`, `Exchange`, `Settings`, `About`, the event names `CHANGED`, `TRAINING`, `MENU`, and the socket messages `Hello`, `Request`, `Reply`, `Event`. This is the contract with the frontend. JSON field names are the Rust field names.
- `crates/core` (`crewdy-core`): everything with no window. It must not depend on Tauri.
  - `state`: `state.json`. Bots, roles, wake words, voice print, primary bot, sidebar flags. Code loads it from disk at each use and saves it after each change, because the app and the `add` command share it. There is no copy in memory.
  - `db`: `crewdy.db`, one SQLite file. `STEPS` holds the migrations. Never change an old step. Each module below holds its own queries.
  - `history`: the turns, tool calls, and agent sessions of each chat, and the search. `redact` masks secrets before a save.
  - `turns`: the queue of each bot, one worker thread for each busy bot. It streams the reply, asks for approvals, and hands the chat to a new agent. A side chat has a place of its own in the queue (`Lane::Side`).
  - `side`: side chats, which know their main chat and give nothing back to it. The ID of a side chat starts with the ID of its main chat, so it goes away with it. Of Crewdy's own tools, a bot has only those that read there. Its sandbox has no place to write, and `Live::ask` refuses each action that is not known to only read (`side::only_reads`), with no way to say yes. Antigravity runs no command there, because Crewdy cannot set its sandbox. The tools of its apps ask as in the main chat.
  - `harness`: the `Harness` trait and one adapter for each agent. `process` starts an agent in its own process group and ends all of it on Stop. `models` asks the agent for its own list, so Crewdy keeps no names of models. An agent can keep the last model in a resumed session, so each adapter names the default again. `Stub` is the test agent. A new harness is one more entry in `ALL`.
  - `approvals`: what runs, what asks, and the rules. A delete, a message, money, and a password always ask. An "always allow" rule holds one exact action. `audit` is the append-only log. `drafts` has the text fields of a message that goes out through an app. The person can change them on the card, and `Crewdy::decide` checks the new text again.
  - `shell`: reads a shell line as the shell does. Claude Code reviews each action itself, so there it only finds the sensitive ones. Codex and Antigravity have only a sandbox, so there each line asks unless `is_plain` knows that it stays in the bot's folder.
  - `profile`: the full instructions text of a bot, from its role, `bots/<id>/instructions.md`, and its memories.
  - `gateway`: the tools that Crewdy gives to every agent, over MCP at `POST /mcp`. Each turn gets its own token, which ends with the turn. The gateway checks each call itself. A tool that makes or resumes scheduled work, or that deletes, calls `ask_first`, because text that a bot read can be behind the call. A call must return in under 50 seconds, because Claude Code gives up after 60. Only a call of Codex waits longer, while the person is away (`waits_in_gateway`).
  - `memory`: what the bots know about the person. "Remember…" from the person saves a fact with the person's own words at once. Each other fact of a bot is a proposal, and the person says yes to it in the chat. `learn` finds facts in new messages in the background. It saves with no yes, after code checks that each quote is real and a second model call agrees.
  - `routines`: the scheduled work of a bot, its runs, and the thread that starts it. `schedule` reads the cron text, and the date of work that runs once. A reminder starts no agent, so a bot makes one with no question and also while the person is away, but only in a turn of the person, as a notice, and at most 3 in one turn. `begin` turns work with one date off in the same save as its run, so a crash cannot bring it twice. `may_be_quiet` says which runs can end with no message.
  - `chats`: groups and channels. A chat ID is a bot ID, or the ID of a group or a channel. The first bot leads. `delegate` lets a bot ask another one in the same chat, with limits on depth and count.
  - `outgoing`: finds private details in a message before a bot sends it, for the approval card.
  - `attached`: the files that the person attaches. A draft waits outside every bot folder, then each bot that gets the prompt gets a copy in `files/attached/`. The type comes from the bytes. `for_agent` decides what goes as bytes and writes the note that names each file. What is in a file never counts as the words of the person, so it makes no memory. `pdf` reads the text of a PDF with `lopdf`.
  - `forms`: reads and fills the fields of a PDF form with `lopdf`. The tool `pdf_fill` always asks, and the card shows each value and the filled file. The changes go at the end of the file, so the old bytes stay. `bots/<id>/forms` keeps what the person said yes to, and `changed` puts a warning on the card when a call names a filled form that is not that file. A rule does not count then. A signed form, a form for Adobe only, and a password field are refused.
  - `files`: the files of each turn, the preview, and Save a copy. A path must stay in the work folder after `canonicalize`. Never open a file that a bot made, because it can be a program. `made` compares the work folder before and after a turn.
  - `tasks`: what each bot works on, and what needs the person. `pages`: Markdown pages of the bots, with a revision for each save. A save with an old revision fails.
  - `skills`: saved instructions that `/name` puts in the prompt. It also reads `skills/<name>/SKILL.md` in the data folder.
  - `fetch`: gets a public web page for a tracker with `curl`, and refuses addresses on this computer or a private network. A tracker starts its bot only when the text of the page changes.
  - `apps`: the connected apps and what each tool may do. A tool of a new app asks at each call. A tool that an app adds later stays hidden. `catalog` reads app sources in the Agent Plugins format. `connect` starts apps, and starts a local one only when the person approved its command and its code. `calls` checks and runs each call of a bot, and marks the result as data.
  - `mcp`: the MCP client. `web` sends each request with `curl`, with every secret through standard input. `signin` is OAuth with PKCE. `secrets` keeps the tokens in the Keychain or the Secret Service, or in the temp data folder in test mode. `hash` is SHA-256.
  - `setup`: finds the skills, memory files, and MCP servers of Claude Code and Codex. It never writes those files and never copies a key.
  - `outside`: agents outside Crewdy that ask a bot over `POST /mcp` or `crewdy mcp`. Each has its own token, bots, and level. Its prompt has the authority of a bot, never of the person.
  - `phone`: messages from the person's phone through their own Telegram bot. Crewdy asks Telegram for them, so no port opens. One account can write, after it sent a code. A turn from there has the origin `phone`: it saves no memory with no yes, and an approval gets its answer only in Crewdy.
  - `sandbox`: the preset, sites, and folders for the commands of a bot. It writes the limits for the own sandbox of Claude Code and of Codex. `Walls::read_only` closes every place to write, for a side chat. Antigravity has a sandbox with no settings, so there each unknown command asks.
  - `browser`: the browser of each bot, with a profile of its own in `bots/<id>/browser`. At most 3 run at one time. `pipe` talks to Chrome, `proxy` checks each address before it connects, `policy` decides which action asks, and `page.js` reads the page in a world of its own. `login` puts what the person typed on the page and on no other site. `teach` writes down what the person does while they teach a routine. A bot never gets a password, a code, or a card number.
  - `talk`: when a bot listens for an answer with no name, and when the person cuts in. It has only the decisions, and `api::listen` runs them.
  - `ideas`: the work that a bot suggests once a day. The turn that asks is outside the queue and the chat, and `may_use` lists the only tools that work in it. Start sends the prompt with the origin `idea`, which is never the word of the person.
  - `makes`: the skills and the bots that a bot makes, after `ask_first` shows the full text. `comments`: what the person writes about a part of a page. A line that starts with `>` is a quote, so `memory::own_words` drops it.
  - `away`: when the person is away, and the stricter rules for that time. Call `Crewdy::judge` and not `approvals::judge`, because an "always allow" rule does not count then. A tool that starts scheduled work calls `starts_work` first.
  - `desk`: Crewdy outside its window. The text that a person speaks while they hold a key, its clean-up, and a picture of a part of the screen. The keys and the windows are in `crates/app`.
  - `checks`: the Setup Checklist and the usage of each plan, with only the numbers that a provider gives.
  - `import`: bots from another app. Known formats go through code. Other text goes to an agent with every tool refused, and code keeps only facts that are in the text word for word.
  - `share`: a chat as one HTML file with no script. `personal` finds the private details in it. `bugs`: the text of a report, which never holds words of a chat.
  - `models`: gets the speech models with `scripts/fetch-models.sh`, from the Setup Checklist or with `crewdy fetch-models`.
  - `mascot`: the letter and the color of a bot. The pictures are in `frontend/src/brand/mascot`.
  - `speech`: `Listener` (Silero VAD gate, then the sherpa-onnx keyword spotter, then streaming speech-to-text, then voice match) and `Engine::enroll`.
  - `bpe`: turns a typed name into the BPE tokens that the zipformer keyword model knows, so wake words need no training data.
  - `platform`: what differs on macOS and Linux. Tones, speech (`say` or `spd-say`), voices, launch at login, opening links, and the microphone (`open_mic`, `mic_rate`). Start a system program with `platform::command`, because an AppImage changes the folders where programs find their libraries.
  - `settings`: load, check, and save `settings.json`.
  - `api`: `Crewdy::call(cmd, args)` runs every command that a frontend can call. The `Host` trait holds what differs between the app and test mode: events, clipboard, tray, sounds, speech. `deliver` puts a prompt in the bot's queue. `listen` is the microphone loop.
- `crates/server` (`crewdy-server`): one WebSocket on 127.0.0.1. A new token at each start, checks of the Host and Origin headers, and `Events` to send events to every client. In test mode it also serves `frontend/src`.
- `crates/app` (`crewdy`, the binary): the Tauri shell. It starts core and the server, then the window, the tray menu, the macOS menu, and the `listen` thread. It has no Tauri commands. `desk` has the quick chat and the island window, and `mac` calls macOS for the notch, the keys, and the typing. `crewdy quick` opens the quick chat. `crewdy serve --test` runs core and the server with no window, a temp data folder (`CREWDY_DATA_DIR`), no sound, and the stub harness.
- `frontend/src`: plain HTML, CSS, and JavaScript with no build step and no framework. Tauri serves it as `frontendDist`, with `withGlobalTauri` on. `bridge.js` connects to the server with the address and token in `window.__CREWDY__` (the app) or `#token=` (a browser). `app.js` calls the commands with `invoke` and redraws on the `changed` event. `work.js` has the Tasks and Pages screens, `apps.js` has Connect Apps, Outside agents, and Your setup, `setup.js` has the sandbox, the checklist, usage, and the spoken answer, `share.js` has import, share, and reports, `files.js` has attached files, the files of a bot, and the model of a bot, `phone.js` has the Phone settings, `ideas.js` has ideas, comments, quotes, and the rules while the person is away, `desk.js` has the quick chat, which is `index.html?quick`, `drafts.js` has the fields of a message on its approval card, and `side.js` has the side chats. They load before `app.js`, which has the rest. `island.html` is the page of the island at the notch.
- `frontend/tests`: Playwright tests. `run.mjs` runs them. `app.test.mjs` and `*.page.mjs` use the fake bridge in `mock.js` and `mock-*.js`, with the helpers in `page-kit.mjs`. `server.test.mjs` and `*.server.mjs` start `crewdy serve --test` for each test and use the real core, with the helpers in `server-kit.mjs`. To run one part, give its name: `node frontend/tests/run.mjs page webkit app`. Tauri does not serve this folder.

A bot `id` never changes, so a rename keeps the chat and the avatar. A new install starts with no bots, and the UI shows a welcome page.

## Rules

- A new command goes in `Crewdy::call` in `crates/core/src/api.rs`, and its types in `crates/protocol` when the frontend reads them. The frontend can call nothing else. Add a test in `frontend/tests/server.test.mjs`, or in the `*.server.mjs` file of its part, when a person can see the command work.
- The CSP in `crates/app/tauri.conf.json` and the server's page policy block inline scripts and inline styles, so keep all code in the `.js` and `.css` files.
- Put logic in `crates/core`, with a unit test. Do not add Tauri, network, or UI code to core.
- The server binds 127.0.0.1 only and needs the token. Do not bind another address. Remote access (issues 29 and 35) needs its own sign-in first.
- Speech tests are for later. Tests use typed prompts.
- A key or a token of an app never goes in a command line, an agent's config, the database, or a log.
- Never start an agent with a flag that skips its approvals or its sandbox. Each adapter must send a sensitive action through `Listen::ask`.
- In test mode the test agent runs `run <command>`, `tool <name> <json>`, `write <path> <text>`, `read <path>`, `slow`, and `fail` prompts with no network. In a turn for ideas it runs the lines of the bot's instructions that start with `tool` or `run`.

## Repo notes

- `decisions.tsv` is the decision log, and `tmp/` holds scratch scripts. `.git/info/exclude` keeps both out of git.
- `gen/` folders hold Tauri schemas that the build makes. `.gitignore` has them.
- `docs/issues/` holds the issue card images. `docs/mascot/` holds the mascot previews for issue 10. The mascot source art is in `../assets/mascot`, outside this repo.
- This file is a copy of `CLAUDE.md` for Codex. Change both files together.
