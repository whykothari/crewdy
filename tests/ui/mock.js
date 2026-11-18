// Test double for the Tauri bridge, so the page renders in a plain browser.
const views = {
  page: "NOVA",
  hosts: ["Dot", "Grok Bot"],
  pending: [],
  listening: true,
  lines: ["Waiting for Nova", "Nova: What is on my calendar today", "No reply yet", "3 prompts this week"],
  history: { NOVA: [
    { time: 1762880400, prompt: "What is the weather", answer: "Sunny and 18 degrees.", answered: 1762880412 },
    { time: 1762884000, prompt: "What is on my calendar today", answer: "You have two meetings: design review at 10 and a call with Sam at 2.", answered: 1762884019 } ] },
  setup: { models: true, voice: true, address: "https://a.trycloudflare.com", words: ["NOVA"],
    assistants: [
      { name: "Dot", bot: "NOVA", word: "Nova", host_name: "Nova", icon: null, voice: null, speed: 1, name_problem: null, alias_name: null, alias_icon: null, has_word: true, signed_in: false, wake_ready: false, primary: false, pinned: false, hidden: false, unread: false },
      { name: "Grok Bot", bot: "GROK", word: "Grok", host_name: "Grok", icon: null, voice: null, speed: 1, name_problem: null, alias_name: null, alias_icon: null, has_word: false, signed_in: false, wake_ready: false, primary: false, pinned: false, hidden: false, unread: false } ] },
};
window.calls = [];
const mockAccount = { configured: true, signed_in: false, email: null, display_name: null, picture: null, plan: null, callback: "http://127.0.0.1:47823/auth/callback" };
const mockSettings = { launch_at_login: false, menu_bar: true, appearance: "system", voice: null, speed: 1, speak_replies: true, listening: true, wake_sound: true };
window.mockSettings = () => mockSettings;
window.mockSignIn = (change) => { Object.assign(mockAccount, { signed_in: true, email: "abc@example.com" }, change); mockEmit("account"); };
const listeners = {};
const images = {};
let training = null;
const bot = (id) => views.setup.assistants.find((a) => a.bot === id);
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
// Acts as the Rust teach command: 5 takes, then a check, unless the name is bad or the person cancels.
async function teach({ bot: id, name }) {
  if (!/^[A-Za-z ]{2,20}$/.test(name)) throw "Use English letters and spaces only";
  const run = (training = { cancelled: false });
  for (let take = 1; take <= 6; take += 1) {
    mockEmit("training", take);
    await wait(window.mockTakeMs ?? 40);
    if (run.cancelled) throw "Cancelled";
  }
  if (name.toLowerCase() === "mumble") throw `could not hear "${name.toUpperCase()}" in every take: choose another name`;
  const original = name.toLowerCase() === bot(id).host_name.toLowerCase();
  Object.assign(bot(id), { word: original ? bot(id).host_name : name, alias_name: original ? null : name, has_word: true });
  return name;
}
const commands = {
  view: () => structuredClone(views),
  open_page: ({ bot: id }) => { views.page = id; },
  copy_setup: () => "Setup prompt copied",
  teach_wake_name: teach,
  stop_teaching: () => { if (training) training.cancelled = true; },
  set_alias_icon: ({ bot: id, png }) => { images[id] = `data:image/png;base64,${png}`; bot(id).alias_icon = Date.now(); },
  remove_alias_icon: ({ bot: id }) => { delete images[id]; bot(id).alias_icon = null; },
  alias_icon: ({ bot: id }) => images[id],
  host_icon: () => { throw "no host icon"; },
  copy_join_setup: ({ host }) => `Setup prompt copied. Paste it into each bot that you want on ${host} in the next 15 minutes`,
  sync_bots: () => "Asked 1 bot for its name and picture",
  copy_server_url: () => "Server URL copied",
  save_routine: ({ bot: id, url, key }) => {
    if (!url.startsWith("https://")) throw "Paste the webhook URL from the routine. It starts with https://";
    if (!key) throw "Paste the key from the routine";
    bot(id).wake_ready = true;
  },
  import_bots: ({ bots }) => {
    for (const p of views.pending.filter((p) => bots.includes(p.bot))) {
      views.setup.assistants.push({ name: p.host, bot: p.bot, word: p.name, host_name: p.name, icon: null, name_problem: p.problem, voice: null, speed: 1,
        alias_name: null, alias_icon: null, has_word: false, signed_in: true, wake_ready: false });
    }
    views.pending = [];
    return bots.length;
  },
  voices: () => ["Albert", "Samantha"],
  set_voice: ({ bot: id, voice, speed }) => { Object.assign(bot(id), { voice, speed }); },
  open_setup: () => {},
  account_view: () => structuredClone(mockAccount),
  sign_up: ({ email }) => { mockAccount.signed_in = false; return `Open the email from Crewdy to confirm your account, then log in`; },
  log_in: ({ email, password }) => {
    if (password !== "correct horse") throw "Invalid login credentials";
    Object.assign(mockAccount, { signed_in: true, email, plan: "free" });
    return "You are logged in";
  },
  magic_link: ({ email }) => `Open the link that Crewdy sent to ${email} on this computer`,
  sign_in_with: () => "Finish the sign-in in your browser",
  log_out: () => { Object.assign(mockAccount, { signed_in: false, email: null, plan: null }); },
  settings: () => structuredClone(mockSettings),
  set_settings: ({ settings }) => {
    if (!["system", "light", "dark"].includes(settings.appearance)) throw "Use system, light, or dark";
    Object.assign(mockSettings, settings);
    views.listening = settings.listening;
  },
  clear_history: () => { views.history = {}; },
  send_prompt: ({ bot: id, text }) => {
    if (!text.trim()) throw "Type a prompt first";
    if (window.mockSendError) throw window.mockSendError;
    (views.history[id] ??= []).push({ time: Math.floor(Date.now() / 1000), prompt: text.trim(), answer: "", choices: [] });
  },
  ask_intro: ({ bot: id }) => { calls.push(["intro", id]); },
  dictate: ({ bot: id, task }) => { if (!views.listening) throw "Wake names are paused. Click Paused in the top bar to listen again."; },
  copy_chat: ({ bot: id }) => { if (!views.history[id]?.length) throw "This chat is empty"; },
  open_link: () => {},
  open_url: ({ url }) => { if (!/^https?:\/\//.test(url)) throw "Crewdy opens only web links"; },
  copy_text: () => {},
  set_pinned: ({ bot: id, pinned }) => { bot(id).pinned = pinned; },
  set_hidden: ({ bot: id, hidden }) => { bot(id).hidden = hidden; },
  set_unread: ({ bot: id, unread }) => { bot(id).unread = unread; },
  set_primary: ({ bot: id }) => {
    const old = views.setup.assistants.find((a) => a.primary);
    if (old && old.bot !== id) Object.assign(old, { primary: false, pinned: true });
    Object.assign(bot(id), { primary: true, hidden: false });
    const rank = (a) => (a.primary ? 0 : a.pinned ? 1 : 2);
    views.setup.assistants.sort((a, b) => rank(a) - rank(b));
  },
  delete_bot: ({ bot: id }) => {
    if (bot(id).primary) throw "Replace the primary bot before you delete it";
    views.setup.assistants = views.setup.assistants.filter((a) => a.bot !== id);
    delete views.history[id];
    if (views.page === id) views.page = views.setup.assistants[0]?.bot ?? "";
  },
  speak_text: () => {},
  about: () => ({ version: "0.2.0", data_folder: "/tmp/crewdy" }),
  quit_app: () => {},
};
window.__TAURI__ = {
  core: { invoke: async (cmd, args) => { calls.push([cmd, args]); return commands[cmd](args); } },
  event: { listen: async (name, callback) => { (listeners[name] ??= []).push(callback); } },
};
// Acts as the app: an event from Rust, or a wake word that opens a page.
window.mockEmit = (name, payload) => (listeners[name] ?? []).forEach((callback) => callback({ payload }));
window.mockWake = (bot) => { views.page = bot; mockEmit("changed"); };
// Acts as a new bot that signed in and said its name.
window.mockIntro = (bot) => { views.pending.push(bot); mockEmit("changed"); };
window.mockState = () => views;
// Acts as a bot reply, with choices when the bot asks a question.
window.mockReply = (id, answer, choices = []) => {
  const list = (views.history[id] ??= []);
  const last = list.at(-1);
  const now = Math.floor(Date.now() / 1000);
  if (last && last.prompt && !last.answer) Object.assign(last, { answer, choices, answered: now });
  else list.push({ time: now, prompt: "", answer, choices, answered: now });
  mockEmit("changed");
};
