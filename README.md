<p align="center">
  <picture>
    <source srcset="frontend/src/brand/crewdy-horizontal-dark.svg" media="(prefers-color-scheme: dark)">
    <img src="frontend/src/brand/crewdy-horizontal-light.svg" alt="Crewdy" width="280">
  </picture>
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-Apache--2.0-blue?style=for-the-badge&labelColor=black" alt="Licence: Apache-2.0"></a>
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux-lightgrey?style=for-the-badge&labelColor=black" alt="Platform: macOS and Linux">
  <img src="https://img.shields.io/badge/status-early%20preview-orange?style=for-the-badge&labelColor=black" alt="Status: early preview">
</p>

<p align="center"><b>Build a crew of your own bots, and talk to them by voice.</b></p>

![The Crewdy window: a bot list, a chat with Nova, and Nova's profile](docs/readme/app.png)

Crewdy is a desktop app for macOS and Linux. Say the name of a bot, then a prompt. Crewdy writes the prompt as text, sends it to the bot, shows the reply, and reads it aloud.

Crewdy owns each bot: its name, wake word, avatar, voice, instructions, and chat. An agent that you already pay for does the work: Claude Code, Codex, or Antigravity. Crewdy starts the agent's own program on your computer, so it needs no API key.

Wake words, speech-to-text, and voice match run on your computer. Crewdy keeps audio in memory and never saves it.

> [!NOTE]
> Crewdy is an early preview.

## Contents

- [Features](#features)
- [How it works](#how-it-works)
- [Quick start](#quick-start)
- [Use Crewdy](#use-crewdy)
- [Your data](#your-data)
- [Development](#development)
- [Roadmap](#roadmap)
- [Contributing](#contributing)
- [Credits](#credits)
- [Licence](#licence)

## Features

- **A crew of named bots.** Each bot has its own name, wake word, avatar, voice, and chat history.
- **Wake words with no training data.** Type a name, then say it 5 times. Crewdy builds the wake word from the name.
- **Talk back and forth.** After a bot speaks, answer it with no name for a few seconds. Speak while it reads aloud, and it stops.
- **Voice match.** Crewdy sends a spoken prompt only when the voice is yours.
- **On-device speech.** Wake words, speech-to-text, and voice match use local models. No audio leaves your computer.
- **Low CPU in a quiet room.** A small voice detector runs first, and the wake word model runs only when someone talks.
- **Type or talk.** Every bot also has a normal chat box.
- **From any app.** Open a small chat with a key, ask about a part of your screen, or hold a key and speak to type. On macOS, your bots show at the notch while they work.
- **Replies read aloud.** Each bot can have its own system voice and speed.
- **Bring your own agent.** Each bot runs on Claude Code, Codex, or Antigravity, with your own plan. Change the agent of a bot at any time, and the chat goes on.
- **Your choice of model.** Pick the model and the effort of each bot from the list that its agent gives.
- **Pictures, PDFs, and files.** Add them with the plus button, drop them on the chat, or paste a picture. The files that a bot makes show below its answer.
- **A mascot for each bot.** A bot is the first letter of its name, in one of 16 colors. You can use a photo instead.
- **Bots that know you.** A new bot asks you three questions. After that it remembers what you tell it, shows you each fact with your own words, and forgets when you say so.
- **Routines.** Ask for "every weekday at 8, list my meetings", and the bot does it on time while your computer is awake and Crewdy is open. Or choose Teach by doing in Routines and do the task once in the bot's browser. Crewdy writes down the steps and leaves out the passwords, codes, and card numbers that it finds. You check the steps before you save.
- **Reminders.** Say "remind me at 5 to call Sam", and the bot tells you at 5. A reminder runs no agent, and Undo is in the chat.
- **Side chats.** Type `/btw` and a question while a bot works. It answers in a panel on the right, and the main chat stays clean.
- **Groups and channels.** Put several bots in one chat, and mention one with `@`. Bots can ask each other for help, and you see each request.
- **Tasks and pages.** See what each bot works on and what needs you. Bots write pages that you can edit, and each version stays.
- **Comments.** Select words on a page and press Comment. The bot answers, and the page keeps your comment with a link to the answer. In a chat, select a part of an answer to reply to that part.
- **Skills.** Save instructions once and run them with `/name`. Crewdy also reads `SKILL.md` files. A bot can save a skill or make a new bot for you, after you see the full text and say yes.
- **Ideas.** A bot can suggest work once a day. You see the reason and the exact prompt, and nothing starts without you. This is off until you turn it on for a bot.
- **Briefs and trackers.** Get a morning brief of what needs you, or let a bot watch a web page and tell you when it changes.
- **Apps.** Connect any MCP server, such as your calendar or your notes, and choose which bots use which tools. Crewdy keeps the sign-in, and a tool asks you until you mark it as safe.
- **Your own setup.** Bots can use the skills, memory files, and MCP servers that you already have in Claude Code or Codex. This is off until you turn it on.
- **Bots for other agents.** Ask a bot a question from Claude Code or another agent on your computer. You choose the bots it can reach.
- **Your phone.** Write to your bots from Telegram, with a bot of your own that only you can use.
- **Quiet hours.** Bots make no sound at night, and you set how much they may say aloud before you ask.
- **Limits for commands.** Strict, Standard, or Open says which folders and web sites the commands of a bot can reach. Common places for keys and passwords stay closed.
- **A browser for each bot.** A bot opens a web page, reads it, and uses it, in a browser apart from yours. You see the page live and can take the control. You type a password in a box that the bot never sees.
- **You approve risky actions.** A bot asks before it deletes, sends, pays, reads a password file, or leaves its sandbox. Allow it once, always allow that exact command, or refuse. You can change the text of a message to other people before it goes out through an app.
- **Stricter rules while you are away.** You can choose that bots ask for more when your screen is locked, wait up to 12 hours for your answer, and start no new scheduled work.
- **Setup checklist and Usage.** Crewdy tests each part of your setup and says how to fix it. One card for each provider shows what is left of your plan.
- **Bring your bots.** Import assistants from Claude, Codex, Gemini, Grok Bot, or pasted text. You check each one before it joins the crew.
- **Share a chat.** Save a chat as one web page with no script. Crewdy shows the private details in it first, and hides the ones that you choose.
- **A full history.** Search each chat, see each tool that a bot used, and read the activity log.
- **Local only.** The app talks to its window over one WebSocket on 127.0.0.1, with a new token at each start.

## How it works

```mermaid
flowchart LR
  MIC[Microphone] --> VAD[Voice detector]
  VAD --> WAKE[Wake word]
  WAKE --> STT[Speech-to-text]
  STT --> MATCH[Voice match]
  MATCH --> QUEUE[Turn queue of the bot]
  QUEUE --> AGENT[Claude Code, Codex, or Antigravity]
  AGENT -->|asks before a risky action| YOU[You allow or refuse]
  YOU --> AGENT
  AGENT --> REPLY[Show and speak reply]
```

1. A small voice detector checks the microphone. The wake word model runs only while someone talks.
2. The wake word model hears the name of a bot and checks it again on the last 2 seconds of audio. A near miss gives the same name a second chance for 6 seconds.
3. While Crewdy reads a reply aloud, and for 0.5 seconds after, it ignores the microphone. A reply that says a bot name cannot wake that bot.
4. The speech model writes the prompt. It stops after 1.5 seconds of silence.
5. Voice match compares the wake word and the prompt with your voice print. Crewdy does not send a prompt in another voice.
6. Crewdy does not send a prompt that ends with "cancel".
7. Crewdy puts the prompt in the queue of the bot and starts its agent. A bot does one turn at a time, and different bots work at the same time.
8. Crewdy shows the reply while the agent writes it. A risky action waits for you.
9. Crewdy saves the reply and reads it aloud.

A prompt that you type in the chat starts at step 7.

## Quick start

You need [Rust](https://rustup.rs) (edition 2024) and Git. Crewdy has no release builds yet, so you build it from source.

### macOS

Get the speech models, build the app, and open it:

```bash
./scripts/fetch-models.sh
```

```bash
./scripts/build-app.sh
```

```bash
open target/Crewdy.app
```

Allow the microphone when macOS asks. macOS shows this prompt only for a bundled, signed app. The build script signs Crewdy with your Apple Development or Developer ID certificate, so macOS asks only once. With no certificate, the script signs ad hoc, and macOS asks again after each build.

To run Crewdy with no microphone prompt:

```bash
cargo run -p crewdy
```

### Linux

Crewdy runs on Ubuntu 24.04 or newer, on Debian 13, and on Fedora 43 or newer, on x64 and arm64. There is no release yet, so build it on Ubuntu 24.04. Install the build libraries and `speech-dispatcher`, which gives the `spd-say` voice:

```bash
sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libasound2-dev pkg-config build-essential speech-dispatcher
```

```bash
./scripts/fetch-models.sh
```

```bash
cargo run --release -p crewdy --features tauri/custom-protocol
```

Linux has no microphone prompt. GNOME can need the AppIndicator extension to show the tray icon.

To make a `.deb`, an `.rpm`, and an AppImage in `target/release/bundle`:

```bash
./scripts/build-linux.sh
```

The packages do not have the speech models. Get them in the Setup checklist, or run `crewdy fetch-models`.

## Use Crewdy

### Add a bot

Install and sign in to at least one agent first: [Claude Code](https://claude.com/claude-code), [Codex](https://openai.com/codex), or [Antigravity](https://antigravity.google). Crewdy shows which ones are ready.

Click Add a bot, then give a name and choose the agent. A name has 2 to 20 English letters or spaces, and two bots cannot have the same name.

Crewdy then asks you to teach the wake name. Say the name after each tone, 5 times. These takes also update your voice print. The first time, Crewdy also asks you to read one sentence aloud, which makes voice match much better. You can skip it, and do it later from the Setup checklist. Crewdy saves the name only when it hears it in at least 4 of the 5 takes.

To teach a wake word from the command line:

```bash
cargo run -p crewdy -- add Nova
```

If the Setup checklist says that the voice model is old, click Get the new model. Crewdy then forgets your voice and the wake names, so record them again.

### Talk to a bot

Say the name of the bot, then your prompt. Stop talking to send it. To stop a prompt, end it with "cancel". You can also type a prompt in the chat of the bot.

After a bot speaks, a soft tone says that it listens. Answer it with no name. Say "thanks" or "stop" to end the talk. Change the time to answer in Settings, or turn it off. Crewdy sends an answer only when the voice matches yours.

### Use Crewdy from any app

On macOS, click the menu bar icon or press ⌃⌥Space for a small chat. A right click on the icon opens the menu. Press ⌃⌥⇧Space to pick a part of the screen first, and ask about it. On Linux, add a keyboard shortcut for the command `crewdy quick`.

On macOS, a bot that works or needs you also shows at the notch, or at the top of a screen with no notch. Move the mouse there to see all bots.

To type by voice in any app, open Settings, then Desktop, and choose a key to hold. Hold it, speak, and let go. macOS asks you once to allow it. Speech-to-text runs on your computer, and Crewdy keeps neither the sound nor the text.

### Ask on the side

Type `/btw` and a question, or open the chat menu and choose Ask on the side. The bot knows the main chat so far, and answers also while it works. It can read your files there, but it changes none. Nothing of a side chat goes in the main chat or in the memories. Send to the main chat puts an answer in your text box. Past side chats in the same menu has the ones from before.

### Get a reminder

Ask a bot: "Remind me at 5 to call Sam". You can also make one in Routines. If your computer is asleep at that time, the reminder comes right after it wakes. A routine can also run once, at a date that you choose. A new routine with a schedule stays quiet when it finds nothing to report, and you can turn that off in its sheet.

### Give a bot a file

Click the plus button in the chat box, drop files on the chat, or paste a picture. A prompt takes up to 8 files of 10 MB each: PNG, JPEG, GIF, and WebP pictures, PDFs, and text files. Codex and Antigravity get the text of a PDF and not its pages, so they cannot read a scan.

The files that a bot makes or changes show below its answer, and the newest ones are in Files in its details. Click one to see it, to find it in its folder, or to save a copy. Crewdy never opens a file of a bot, because it can be a program.

### Let a bot fill in a PDF form

Give a bot a form and tell it what to put in. A card shows each value first, with a link to the filled file. After your yes, the copy is in the folder of the bot with "(filled)" in its name, and your form stays as it was. When a bot sends a filled form that is not the file you said yes to, the card warns you. Crewdy does not fill in a password field, a signed form, or a form that only Adobe can open.

### Put bots in a group

Click the plus button, then New group. A prompt with no `@name` goes to the lead bot. A channel is the same for one subject, with a purpose that each bot in it knows.

### Watch a web page

Ask a bot: "Watch this page each hour, and tell me when the price is under 300 dollars". You see the address, the schedule, and what it looks for, and say yes. Crewdy reads the page itself and starts the bot only when the text changes.

### Let a bot use a web site

Ask a bot: "Open example.com and tell me what it says". The bot needs Google Chrome, Chromium, Microsoft Edge, or Brave on your computer. It gets its own copy with no sign-ins of yours. A site that is not on the list of the bot asks you first, and so does each click that can send, buy, delete, or change something.

When a site needs a password, the bot asks you to sign in. Check the site in the box, then type. The password goes to that site only. You can keep it in the Keychain, or in the Secret Service on Linux, and each later use still needs your click. To use the page yourself, open Computer in the details of the bot and click Take control.

### Let a bot suggest work

Open the details of a bot, then Ideas, and turn it on. Once a day, the first time that you use the computer after 9:00, the bot looks at its chat and its pages and puts up to 3 ideas in Tasks. This uses your plan. In that time it can only read. Press Start to send the prompt that you see, or Not now, and the idea does not come back.

### Leave the computer

Choose I am away in the Crewdy menu, or lock the screen. Some Linux desktops do not tell Crewdy about a locked screen. There, use the menu. In Settings, then Approvals, choose Stricter to change what bots can do in that time: your "always allow" rules ask too, a question waits up to 12 hours in place of 30 minutes, and no bot starts new scheduled work. When you are back, one card shows what waits for you and what finished.

### Connect an app

Open Settings, then Apps, and click Connect apps. Paste the web address of an MCP server, or the command that starts one. Crewdy shows the command of a local app and waits for your yes before it starts. Then choose the bots, and for each tool whether it asks you each time or may read with no question. A tool that deletes, sends, or pays always asks.

An app source is a folder or a Git repository with apps in the open [Agent Plugins](https://agent-plugins.org/specification) format. Add one to see its apps in the same window. Crewdy has no app source of its own yet.

### Ask a bot from another agent

Open Settings, then Outside agents. Add an agent, choose what it can do and its bots, and copy the setup line that Crewdy shows. The agent then has the tools `list_bots` and `bot_status`, and with "Can give tasks" also `ask_bot`. It never speaks for you: an action that needs a yes still asks you in Crewdy. `codex exec` cannot ask you anything, so there Codex can only look at your bots.

### Write to your bots from your phone

Open Settings, then Phone. In Telegram, @BotFather makes a bot for you and gives you its key. Paste the key in Crewdy, then send the code that Crewdy shows to your new bot. From then on, your messages go to your bots, and the answers come back. Start a message with a name to choose the bot.

Your computer must be awake, and Crewdy must be open. Only your Telegram account can write. A step that needs your approval waits in Crewdy. Telegram can read these messages, so do not send passwords.

### Bring bots from another app

Open the menu, then Import. Give an export file or paste the text. Crewdy reads the formats that it knows by itself. For other text, the agent that you choose finds the bots, with no tools. Check the bots, their facts, and their routines, then import them. Imported routines stay off until you turn them on.

### Report a problem

Choose Report a problem in the menu. You see the exact text first, and it holds no prompts, replies, or files. Crewdy then opens a new issue in your browser. Reports are public, and you submit it there.

## Your data

Crewdy keeps all data on your computer, in one folder:

- macOS: `~/Library/Application Support/Crewdy`
- Linux: `~/.local/share/crewdy`

| File | What it holds |
| --- | --- |
| `state.json` | Bots, wake words, voice print, primary bot, and sidebar flags |
| `crewdy.db` | The chats, the tools that bots used, the memories, the routines, the groups, the tasks, the pages and your comments, the ideas, the skills, the apps, the outside agents, the rules, and the activity log |
| `bots/<id>/` | The instructions of a bot, and `files/`, the folder where it works. `files/attached/` has the files that you gave it. They go when you delete the chat |
| `drafts/` | The files that you add to a prompt, until it goes |
| `bots/<id>/forms/` | A copy of each filled form that you said yes to |
| `bots/<id>/browser/` | The browser of a bot: its cookies, history, and the accounts it is signed in to. Reset in the Computer section deletes it |
| `skills/<name>/SKILL.md` | Skills that you put there yourself. Crewdy finds them, and they stay off until you turn them on |
| `app-sources/` | A copy of each app source that is a Git repository |
| `plugin-data/<name>/` | The files that a local app keeps |
| `settings.json` | App settings |
| `avatars/<id>.png` | Bot avatars, 256 px |
| `models/` | The speech models from `fetch-models.sh` |

Crewdy hides passwords and keys before it saves a chat. Only your user account can open the chats. The agent that you choose for a bot sends its prompts to the company behind that agent.

The keys and sign-in tokens of your apps, and the site passwords that you choose to keep, are in the macOS Keychain, or in the Secret Service on Linux. No agent gets them.

Crewdy saves no audio. The voice print is a list of numbers, not a recording.

## Development

### Layout

The repo is one Cargo workspace and one web frontend. Dependencies point one way: app, then server, then core, then protocol.

| Folder | What it is |
| --- | --- |
| `crates/protocol` | The serde types that the backend and the frontend send to each other. No logic. |
| `crates/core` | Crewdy with no window: bots, chat history, agents, approvals, wake words, speech, sounds, and every command (`api`). No Tauri. |
| `crates/server` | One WebSocket on 127.0.0.1 with a token, for the window, a browser, and tests. |
| `crates/app` | The Tauri desktop app: window, tray, menu, and microphone thread. Also `crewdy serve --test`. |
| `frontend/src` | The window: plain HTML, CSS, and JavaScript, with no build step and no framework. |
| `frontend/tests` | Playwright tests of the window, with a fake bridge and with the real core. |
| `scripts` | Model download, app build, and test scripts. |

The window and a browser send every command over the same WebSocket. The server listens on 127.0.0.1 only, makes a new token at each start, and refuses another Host or Origin. Other computers and other web pages cannot use it. The CSP in `crates/app/tauri.conf.json` blocks inline and remote scripts.

### Open the window in a browser

This command starts the real core with a temp data folder and the stub harness, with no window and no sound. It prints an address with a one-time token. Open the address in Chrome to use DevTools.

```bash
cargo run -p crewdy -- serve --test
```

To see each request of the app in the terminal:

```bash
CREWDY_LOG=1 cargo run -p crewdy
```

### Test

Run every layer and write one report page, `target/test-report/index.html`, with the result, time, log, and screenshots of each layer:

```bash
./scripts/test-all.sh
```

To run some layers only, name their groups: `rust`, `server-chromium`, `server-webkit`, or `page`. GitHub runs the four groups at the same time.

Unit tests of all crates:

```bash
cargo test --workspace --lib --bins
```

Window tests in Chromium and WebKit, with a fake bridge (`*.page.mjs`) and against the real core (`*.server.mjs`), in `frontend/tests`. They also check the speed and memory of the page. They need Node.js 22 or newer and get Playwright with `npx`.

```bash
./scripts/test-ui.sh
```

Speech flow tests, with the real models and speech from the macOS `say` command. A sandbox can stop `say` from making audio, so run these tests outside a sandbox. `test-all.sh` does not run them.

```bash
cargo test -p crewdy-core --test flow
```

The CPU cost of the wake word step for 30 seconds of room noise and 30 seconds of talk:

```bash
cargo test --release -p crewdy-core --test flow wake_listening_cost -- --ignored --nocapture
```

A Linux build check on Debian in Docker, to find Linux build errors from a Mac. It needs a running Docker engine.

```bash
./scripts/check-linux.sh
```

## Roadmap

- An agent for Grok Build.
- Signed releases with updates.
- Remote access, with its own sign-in first.

## Contributing

Contributions are welcome. Open an issue before a large change, so we can agree on the plan first.

- Put logic in `crates/core`, with a unit test. Core has no Tauri, network, or UI code.
- Add each new command to `Crewdy::call` in `crates/core/src/api.rs`. The frontend can call nothing else.
- Keep all frontend code in `.js` and `.css` files. The CSP blocks inline scripts and styles.
- Run `./scripts/test-all.sh` before you open a pull request.

Do not report a security problem in a public issue. Use **Report a vulnerability** on the Security tab of this repository.

## Credits

Crewdy uses these projects:

- [Tauri](https://tauri.app) for the desktop app
- [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) for wake words, speech-to-text, and voice match
- [Silero VAD](https://github.com/snakers4/silero-vad) for voice detection
- [3D-Speaker](https://github.com/modelscope/3D-Speaker) for the voice match model
- [Inter](https://rsms.me/inter/) for the font on Linux

### Models

| Job | Model | Licence |
| --- | --- | --- |
| Wake words and speech-to-text | sherpa-onnx-streaming-zipformer-en-2023-06-26 | Apache 2.0, trained on LibriSpeech (CC BY) |
| Voice detection | silero_vad (Silero VAD v4) | MIT |
| Voice match | 3dspeaker_speech_campplus_sv_en_voxceleb_16k | See the 3D-Speaker project |

### Fonts

Crewdy ships Inter 4.1 (`frontend/src/fonts/InterVariable.woff2`) under the SIL Open Font License 1.1, in `frontend/src/fonts/Inter-LICENSE.txt`. macOS uses SF Pro. Linux uses Inter.

## Licence

Crewdy is under the [Apache License 2.0](LICENSE). The fonts and models above keep their own licences.
