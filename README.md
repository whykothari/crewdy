# Intercom

A Mac menu bar app. Say a name, then a command. Intercom sends the command to the Claude session, Codex session, or bot with that name.

Speech stays on the Mac until Intercom hears a name. It uses Apple's on-device transcriber and has no third-party dependencies.

## How one command moves

1. The app transcribes the microphone on the Mac.
2. A sentence starts with a name: "Atlas, fix the login test." A chime plays.
3. After 1.5 seconds of silence, a 3 second countdown starts. Say "cancel" to stop the send.
4. The app sends the command. A sound tells you the result, and the menu shows it.

Commands to one agent run one at a time, in order.

## Run it

You need macOS 26 or later and Xcode.

```bash
./scripts/build-app.sh
```

```bash
open .build/Intercom.app
```

Allow the microphone when macOS asks. The first start can download Apple's speech model. The build has an ad-hoc signature, so macOS can ask again after a rebuild.

## Add names

Open **Edit names** in the menu, or edit `~/.config/intercom/intercom.json`. Then click **Reload names**. All example names are off until you set `"enabled": true`.

| `tool` | Needs | What Intercom runs |
| --- | --- | --- |
| `claude` | `session`, `folder` | `claude -p --resume <session> --permission-mode auto -- <text>` |
| `codex` | `session`, `folder` | `codex exec --approve-for-me resume --skip-git-repo-check <session> -- <text>` |
| `webhook` | `url`, optional `headers` | HTTP POST with the JSON body `{"agent": "...", "text": "..."}` |
| `command` | `run` | The `run` list, with the text added as the last argument |

`session` is the session title. `folder` is the folder where the session started, because Claude finds a session title from its folder.

Use `aliases` when the transcriber mishears a name. The speech test heard "Grok bot" as "Rockbot", so the example lists "Rockbot" as an alias.

Webhook URLs must use https or localhost. Webhooks and commands send your spoken text to the target that you set.

## Security

Anyone near the microphone, or a TV, can speak a name. Intercom does not recognize your voice. Claude runs in auto mode and Codex routes approvals through automatic review, so a spoken command can run tools with no approval from you. Keep the names on only for sessions where that is safe, and use **Pause listening** when you do not need Intercom.

## Limits

- A name counts only at the start of a sentence. A name in the middle of a sentence does not fire. A sentence that starts with a name can fire by mistake.
- Sending to a session that is open in another window can make two writers on one session. Close the session first.
- Each send to a Claude or Codex session uses your quota, and a large session uses more.

## Test it

```bash
swift test
```

```bash
./scripts/speech-test.sh
```

The speech test uses the macOS voice and an audio file, so it does not use the microphone. To send one command through the delivery code with no speech:

```bash
.build/debug/intercom-check send Atlas "reply with ok"
```
