# Crewdy

A desktop app for macOS and Linux that manages your personal assistants by voice. Say the name of an assistant, then a prompt. Crewdy sends the prompt to that assistant, then shows the answer in its window and reads it aloud. Crewdy imports bots from Dot and Grok Bot.

The app is built with Tauri 2. The window shows one page for each assistant, and an icon in the menu bar gives quick actions. The top bar has back and forward buttons and a button for each side panel. Drag the edge of a side panel to change its width. Drag the sidebar almost closed and it becomes a narrow rail of bot icons. Drag the details panel almost closed to hide it. Double-click the edge to reset the width.

Wake words, speech-to-text, and voice match run on the computer. Audio stays in memory and is never saved. Only the prompt text leaves the computer.

## How one prompt moves

1. A small voice detector checks the microphone. The wake word model runs only while someone talks, so a quiet room costs almost no CPU.
2. The wake word model hears a name that you added, and checks it again on the last 2 seconds of audio. A Ping sound plays. A near miss gives the same name a second chance for 6 seconds, so a second, clearer try wakes the bot. While Crewdy reads a reply aloud, and for 0.5 seconds after, it ignores the microphone, so a reply that says a bot name cannot wake that bot.
3. The speech model writes the prompt. It stops after 1.5 seconds of silence.
4. Voice match compares the wake word and the prompt with your voice print. Another voice gets a Basso sound and no send.
5. A prompt that ends with "cancel" is not sent.
6. Crewdy holds the prompt in its bridge and wakes the assistant. Dot gets a signed MCP event. Grok Bot gets a routine webhook. A Glass sound plays.
7. The assistant calls `crewdy_next_prompt`, does the work, and calls `crewdy_reply`.
8. Crewdy shows the answer and reads it aloud, however late it arrives.

The bridge is an MCP server with OAuth sign-in inside the app. A Cloudflare tunnel gives it a public HTTPS address. Without setup, a temporary tunnel gives a new trycloudflare.com address on each start. Some networks and connector services block those addresses. A named tunnel gives a fixed address on your own domain. Your own tunnel, such as Tailscale Funnel, gives a fixed address with no domain.

## Fixed address with your own tunnel

Use this when you have no domain. Crewdy listens on port 47830, and your tunnel sends the traffic there. This example uses Tailscale Funnel, which is free for personal use.

1. Install Tailscale and sign in. Funnel must be on for your tailnet in the Tailscale admin console.
2. Share port 47830 on the internet. The command prints the address, such as `https://my-mac.tailnet-name.ts.net`.

```bash
tailscale funnel --bg 47830
```

3. Put the address in `settings.json` in the data folder, as `"tunnel_url": "https://my-mac.tailnet-name.ts.net"`. Do not save a tunnel token.

4. Quit and open Crewdy. To stop sharing, run `tailscale funnel reset`.

## Fixed address with a named tunnel

You need a domain whose nameservers are Cloudflare's. The free plan is enough. Grok Bot cannot sign in through Tailscale Funnel or quick tunnel addresses, so it needs this setup.

1. In the Cloudflare dashboard, search for Tunnels and create a tunnel of type Cloudflared. Do not run the install commands, because Crewdy runs cloudflared itself.
2. Copy the tunnel token. It is the long value after `--token`.
3. Add a route of type Published application, for example `crewdy.example.com`, with no path. Set the service URL to `http://localhost:47830`. Do not add an Access policy, because bots cannot pass its login page.
4. Put the address in `settings.json` in the data folder, as `"tunnel_url": "https://crewdy.example.com"`. Save the token in the Keychain. The command asks for the value. Paste only the token.

```bash
security add-generic-password -U -a crewdy -s crewdy-tunnel-token -w
```

On Linux, use `secret-tool store --label="Crewdy tunnel token" service crewdy-tunnel-token username crewdy`.

5. Quit and open Crewdy. The address is `https://` and the hostname, such as `https://crewdy.example.com`. Port 47830 must be free.

## Set up on macOS

```bash
brew install cloudflared
```

```bash
./scripts/fetch-models.sh
```

```bash
./scripts/build-app.sh
```

```bash
open target/Crewdy.app
```

Allow the microphone when macOS asks. The build script signs Crewdy with your Apple Development or Developer ID certificate, so macOS asks only once, not after each build. Without a certificate, it signs ad hoc and macOS asks again after each build.

To see what is set up and what to do next, open the page of each assistant in the Crewdy window.

## Set up on Linux

The target is Ubuntu 24.04 or newer with GNOME. Install the build libraries, `cloudflared`, and `speech-dispatcher`, which gives the `spd-say` voice.

```bash
sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libasound2-dev libxdo-dev libssl-dev pkg-config build-essential speech-dispatcher libsecret-tools
```

```bash
./scripts/fetch-models.sh
```

```bash
cargo run --release --features tauri/custom-protocol
```

The models go to `~/.local/share/crew/models`. Linux has no microphone prompt.

## Alias name, alias icon, and wake name

Each bot has the name and icon from its host platform. You can give it an alias name and an alias icon in Crewdy. Crewdy then shows the alias, and the alias name is the wake word. The details panel always shows the original name and icon, under Original.

1. To teach the wake name, choose Teach wake name, then Start. Say the name after each tone, 5 times. The takes also update your voice print.
2. To set an alias name, click the pencil next to the name, type the alias, and press Return. Or click one of the 4 name ideas under the field. Each idea is fun, short, and easy to say, and it starts unlike every other bot name. Click the arrow for 4 more. Crewdy saves the alias only after it hears it in at least 4 of the 5 takes.
3. To set an alias icon, click the icon. Crewdy keeps a 256 px square crop of it.
4. To go back to the original, choose Use original name or Remove alias icon under the original name.

You can also right-click the bot in the sidebar. A name has 2 to 20 English letters or spaces, and two bots cannot share a name. Aliases stay in Crewdy. The host platforms keep their own names and icons, because no host has a public API to change them.

## Import bots

Each bot connects to Crewdy once and sends its own name and picture. The name on the host platform becomes the wake word, unless you set an alias.

1. Click the person button in the lower-left corner, then choose Sync Bots. The menu bar icon also has Sync Bots.
2. Choose Copy Dot prompt or Copy Grok Bot prompt.
3. Paste the same prompt into each bot that you want on that host. The pairing code works for 15 minutes, for any number of bots. Each bot gets its own bot ID.
4. The bot connects and shows in the New bots list. Clear the check box of each bot that you do not want, then choose Import.
5. Teach the wake name of each new bot. A bot whose name has digits or other letters needs an alias first.

Sync Bots also asks each connected bot for its name and picture again. A new host name stops the old wake word, so teach the new one. A bot with an alias keeps its wake word.

To connect a bot that Crewdy already has, open its page and choose Copy setup prompt. If Dot says that it has no Crewdy tools, attach the plugin to the conversation.

Many bots on one host can use Crewdy. A host keeps one Crewdy plugin for each account, so only the first bot signs in. Each other bot uses the plugin that is there and sends its pairing code in `crewdy_introduce`. Each setup prompt gives the bot its bot ID, and the bot sends that ID with each call. A bot that connected before this change has no bot ID in its routine or event. When a second bot joins on the same host, run Copy setup prompt for the first bot again.

## Wake a Grok bot

A Grok bot wakes by its own routine. The setup prompt asks the bot to make one.

1. Open the Webhook panel of the routine in Grok.
2. On the bot's page in Crewdy, open Configure wake.
3. Paste the webhook URL and the key, then choose Save Routine. Crewdy keeps them in the Keychain or the Secret Service as `crewdy-<bot id>-url` and `crewdy-<bot id>-key`.

## Details panel

Profile shows the alias, the original name and icon, and the bot state. Under them are three groups that open and close: Configure voice, Configure wake, and Connect. A group opens by itself while something in it is not ready. The bot is asleep between prompts, working while a prompt waits for its answer, or not connected. Voice and Speed set how Crewdy reads the replies of this bot. The speech model knows English only.

Activity lists the prompts and replies. Library is empty for now, because bots cannot share files with Crewdy yet.

## Chat

Each bot page shows the whole chat, with a time label when the day changes or after an hour. Each reply shows how long the bot took. Crewdy keeps it in `history.json` in the data folder. Clear Activity in Settings deletes it.

Type a prompt in the text box and press Return to send it. Shift+Return starts a new line. Up in an empty text box brings back your last prompt. The microphone button takes your next words for this bot, with no wake word. The round button pauses or resumes listening, and it becomes Send when you type. Share copies the chat as text.

The + button has Attach files and Teach a task. Attach files puts text files of up to 100 KB into the prompt, because bots take text only. Teach a task takes your next spoken words as the steps of a task, and asks the bot to learn it by name.

Replies show Markdown: headings, lists, quotes, code, and links. A link opens in your browser. Hold the pointer over a message for Copy and Read aloud, or Copy and Send again. ⇧⌘C copies the last reply.

A new bot gets a hidden first prompt. It says hello and asks what to focus on first, with up to 4 answers. Click an answer or press its letter. E, Something else, puts the cursor in the text box. An empty chat has Ask to say hello, which sends the same prompt.

## Sidebar

The primary bot sits first, with a star. Crewdy opens on it at start, and Talk to NAME in the menu bar sends your next words to it. With no primary bot, the item says Choose a Primary Bot…. Pinned bots show as big icons under it. Other bots show as rows with the last message and its age. Hidden bots sit under Hidden Bots, and a new message brings a bot back. A dot marks a bot with an unread reply.

The Listening pill at the right of the top bar pauses wake names. The Crewdy menu bar icon has the same choice: Pause Listening and Resume Listening. While paused, Crewdy closes the microphone, so macOS shows no microphone in use. Crewdy opens it again only to listen or to record a wake name.

Right-click a bot for Pin or Unpin, Make Primary Bot, Mark as Unread, Copy conversation ID (it copies the bot ID, because each bot is one conversation), the alias items, Hide from Sidebar, and Delete. The primary bot has Replace with Different Bot in place of Delete. Delete asks first. It removes the bot, its wake name, icons, and chat from this computer. The bot stays on its host. Pinned, hidden, and primary follow the account. Unread stays on this computer.

Connect apps, at the foot of the sidebar, opens a sheet for each host. Each host keeps its own app connections, such as mail, calendar, and files, so the sheet opens the host settings. Ask Which Apps sends the bot a prompt to list the apps it can use. Crewdy does not see these app accounts.

When the sidebar is a rail of icons, hold the pointer over an icon to see the bot and its last message. The search button in the open sidebar and ⌘K open one box to find any bot or command. The rail has no search button.

## Corner menu and Settings

The corner menu shows the size of your crew. It has Add Bot, Sync Bots, Support, Settings, Log In, Sign Up or Log Out, and Quit. Add Bot asks for the provider first, then copies one setup prompt for all your bots on that host, then imports all the bots that answer. Support has Help Center, Keyboard Shortcuts, Setup Checklist, Send Feedback, and About. The Help Center, feedback, and privacy links are placeholders in `LINKS` in `src/main.rs`.

Settings (⌘,) keeps app settings in `settings.json` in the data folder:

- General: open Crewdy at login (a LaunchAgent on macOS, an autostart entry on Linux), and the menu bar icon.
- Appearance: system, light, or dark.
- Voice: the default voice and speed for bots that have none, and whether Crewdy reads replies aloud.
- Listening: pause the microphone, and the wake sound.
- Account and Privacy: the signed-in account, and Clear Activity.

## Accounts

Accounts use Supabase Auth: email and password, a sign-in link by email, and Sign in with Apple or Google. The account keeps a profile and the bot list (IDs, hosts, names, aliases, voices, and pinned, hidden, and primary). Prompts and replies never leave the computer. A bot from the account shows as not connected on a new computer until its setup prompt runs there.

To turn accounts on:

1. Run the files in `supabase/migrations/` in name order in the Supabase project, for example with `supabase db push`.
2. In Authentication > URL Configuration, add `http://127.0.0.1:47823/auth/callback` to the redirect URLs.
3. Turn on the Apple and Google providers in Authentication > Providers.
4. Copy `.env.example` to `.env` and fill in `CREWDY_SUPABASE_URL` and `CREWDY_SUPABASE_ANON_KEY`. Git ignores `.env`. `./scripts/build-app.sh` reads it, and Crewdy keeps the values from build time. A build without them has no accounts.

Crewdy keeps the session in the macOS Keychain or the Linux Secret Service, under `crewdy-session`.

## After a restart

With a fixed address (`tunnel_url` in `settings.json`), Crewdy keeps bot sign-ins and event subscriptions in `bridge.json` in the data folder, so bots stay connected after a restart. The file holds token hashes, not tokens, and only your user can read it. Without a fixed address, the address changes each time the app starts, so connect each bot again with Copy setup prompt on its page. Prompts that wait, pairing codes, and new bots that you did not import are gone after a restart. The secret store values stay valid while the Grok routine exists.

The computer must stay awake for the tunnel to work.

## Test

The tests use the real models, speech from the macOS `say` command, and mock assistants. On Linux, run only the library and bridge tests, because the flow tests need `say`.

```bash
cargo test
```

This test prints the CPU cost of the wake word step for 30 seconds of room noise and 30 seconds of talk.

```bash
cargo test --release --test flow wake_listening_cost -- --ignored --nocapture
```

This test opens a real public tunnel to the bridge.

```bash
cargo test --test bridge -- --ignored
```

This test opens `Resources/ui` in Chromium and WebKit with a fake Tauri bridge (`tests/ui/mock.js`). It also checks the speed and memory of the page. It needs Node.js and gets Playwright with `npx`. Set `SHOTS` to a folder to keep the screenshots, the trace, and the CPU profile.

```bash
./scripts/test-ui.sh
```

This check builds the app and its tests on Debian in Docker, to find Linux build errors from a Mac. It needs a running Docker engine, for example `colima start` and `docker context use colima`. The first run takes about 10 minutes.

```bash
./scripts/check-linux.sh
```

## Fonts

Crewdy ships Inter 4.1 (`Resources/ui/fonts/InterVariable.woff2`) under the SIL Open Font License 1.1, in `Resources/ui/fonts/Inter-LICENSE.txt`. macOS uses SF Pro. Linux uses Inter.

## Models

| Job | Model | Licence |
| --- | --- | --- |
| Wake words and speech-to-text | sherpa-onnx-streaming-zipformer-en-2023-06-26 | Apache 2.0, trained on LibriSpeech (CC BY) |
| Voice detection | silero_vad (Silero VAD v4) | MIT |
| Voice match | 3dspeaker_speech_campplus_sv_en_voxceleb_16k | See the 3D-Speaker project |
