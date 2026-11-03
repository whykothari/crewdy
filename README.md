# Intercom

A Mac menu bar app. Say a name, then a command. Intercom sends the command to the saved Claude session, saved Codex session, or bot with that name.

The Mac microphone stays off until a small USB-C wake board hears the wake word. This is the same idea as Siri: a small low-power chip checks for one word, and the main computer starts only after a match. Apple does not let other apps use its own wake chip.

Intercom has no third-party dependencies, and speech stays on the Mac until Intercom hears an agent name.

## How one command moves

1. The board hears the wake word and sends the line `WAKE` over USB-C. **Listen now** in the menu does the same with no board.
2. A Ping sound plays. The Mac microphone is now open for 10 seconds. Speech before the Ping is not heard.
3. A sentence starts with a name: "Atlas, fix the login test." A Tink sound plays.
4. After 1.5 seconds of silence, a 3 second countdown starts. Say "cancel" to stop the send.
5. The app sends the command and closes the microphone. A Glass or Basso sound tells you the result, and the menu shows it.

Commands to one agent run one at a time, in order.

## The wake board

The board must send `WAKE` and a newline over USB serial for each match. Intercom opens the first device that matches `wakeDevice` in the config, and it ignores all other lines. The default is `/dev/cu.usbmodem*`. Set `wakeDevice` to the exact path when more than one such device is connected. The firmware is not in this repo yet.

## Run it

You need macOS 26 or later and Xcode.

```bash
./scripts/build-app.sh
```

```bash
open .build/Intercom.app
```

Allow the microphone when macOS asks, at the first wake. The first wake can download Apple's speech model. The build has an ad-hoc signature, so macOS can ask again after a rebuild.

## Name a session

Click the top bar icon. **Sessions to name** lists recent Claude and Codex sessions, with active sessions first. Click **Name**, then type the name to say. The panel then lists it under **Named sessions**. **Rename** changes the name to say, not the title of the real session. **Remove** deletes the saved name. It does not delete the session. The list skips `codex exec` batch runs. A Codex session shows as active if it changed in the last 15 minutes.

Saved names are in a local SQLite file, `~/Library/Application Support/Intercom/intercom.sqlite`. A session stays linked by its id, so you can rename it in Claude or Codex. Neither tool documents the files that the list reads, so a tool update can shorten the list.

| Tool | What Intercom runs from the session folder |
| --- | --- |
| Claude | `claude -p --resume <id> --permission-mode auto -- <text>` |
| Codex | `codex exec --approve-for-me resume --skip-git-repo-check <id> -- <text>` |

Use other spellings when the transcriber mishears a name. The speech test heard "Grok bot" as "Rockbot", so the example lists "Rockbot" as an alias.

## Add bots

Click **Edit bots**, or edit `~/.config/intercom/intercom.json`. Set `"enabled": true`, then click **Reload names**.

| `tool` | Needs | What Intercom does |
| --- | --- | --- |
| `webhook` | `url`, optional `headers` | HTTP POST with the JSON body `{"agent": "...", "text": "..."}` |
| `command` | `run` | Runs the `run` list, with the text added as the last argument |

Webhook URLs must use https or localhost. Webhooks and commands send your spoken text to the target that you set.

## Security

Anyone near the microphone, or a TV, can speak a name. Intercom does not recognize your voice. Claude runs in auto mode and Codex routes approvals through automatic review, so a spoken command can run tools with no approval from you. Keep the names on only for sessions where that is safe, and use **Pause wake word** when you do not need Intercom.

## Limits

- A name counts only at the start of a sentence. A name in the middle of a sentence does not fire. A sentence that starts with a name can fire by mistake.
- Intercom does not send to a Claude session that is open. `claude -p --resume` would run a hidden branch, and the open window never shows it. Close the session first.
- Codex has no list of open sessions, so Intercom cannot make this check for Codex. Close the session first.
- Each send to a Claude or Codex session uses your quota, and a large session uses more.

## Test it

```bash
swift test
```

```bash
./scripts/speech-test.sh
```

The speech test uses the macOS voice and an audio file, so it does not use the microphone. To send one command with no speech, or to use the session database from a terminal:

```bash
.build/debug/intercom-check send Atlas "reply with ok"
```

```bash
.build/debug/intercom-check sessions list
```
