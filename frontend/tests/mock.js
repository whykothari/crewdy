// Test double for the Tauri bridge, so the page renders in a plain browser. It follows the View in crates/protocol.
const newBot = (id, name, change = {}) => ({ id, name, harness: "stub", harness_name: "No agent yet", avatar: null, voice: null, speed: 1,
  name_problem: null, has_word: false, primary: false, pinned: false, hidden: false, unread: false, ...change });
const views = {
  page: "NOVA",
  bots: [newBot("NOVA", "Nova", { has_word: true }), newBot("GROK", "Grok")],
  harnesses: [{ id: "stub", name: "No agent yet" }, { id: "test", name: "Test Harness" }],
  models: true,
  voice: true,
  listening: true,
  lines: ["Waiting for Nova", "Nova: What is on my calendar today", "No reply yet", "3 prompts this week"],
  history: { NOVA: [
    { time: 1762880400, prompt: "What is the weather", answer: "Sunny and 18 degrees.", choices: [], answered: 1762880412 },
    { time: 1762884000, prompt: "What is on my calendar today", answer: "You have two meetings: design review at 10 and a call with Sam at 2.", choices: [], answered: 1762884019 } ] },
};
window.calls = [];
const mockSettings = { launch_at_login: false, menu_bar: true, appearance: "system", voice: null, speed: 1, speak_replies: true, listening: true, wake_sound: true };
window.mockSettings = () => mockSettings;
const listeners = {};
const images = {};
let training = null;
let made = 0;
const bot = (id) => views.bots.find((a) => a.id === id);
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const NAME = /^[A-Za-z ]{2,20}$/;
// Acts as the Rust teach command: 5 takes, then a check, unless the name is bad or the person cancels.
async function teach({ bot: id, name }) {
  if (!NAME.test(name)) throw "Use English letters and spaces only";
  const run = (training = { cancelled: false });
  for (let take = 1; take <= 6; take += 1) {
    mockEmit("training", take);
    await wait(window.mockTakeMs ?? 40);
    if (run.cancelled) throw "Cancelled";
  }
  if (name.toLowerCase() === "mumble") throw `could not hear "${name.toUpperCase()}" in every take: choose another name`;
  Object.assign(bot(id), { name, has_word: true, name_problem: null });
  return name;
}
const commands = {
  view: () => structuredClone(views),
  open_page: ({ bot: id }) => { views.page = id; },
  add_bot: ({ name, harness }) => {
    const clean = name.trim();
    if (!NAME.test(clean)) throw "Use 2 to 20 English letters and spaces";
    if (views.bots.some((a) => a.name.toLowerCase() === clean.toLowerCase())) throw `A bot named ${clean} exists. Choose another name.`;
    if (!views.harnesses.some((h) => h.id === harness)) throw "Choose a harness";
    made += 1;
    const id = `BOT${made}`;
    views.bots.push(newBot(id, clean, { harness, harness_name: views.harnesses.find((h) => h.id === harness).name }));
    return id;
  },
  set_harness: ({ bot: id, harness }) => {
    const found = views.harnesses.find((h) => h.id === harness);
    if (!found) throw "Crewdy does not know this harness";
    Object.assign(bot(id), { harness, harness_name: found.name });
  },
  teach_wake_name: teach,
  stop_teaching: () => { if (training) training.cancelled = true; },
  set_avatar: ({ bot: id, png }) => { images[id] = `data:image/png;base64,${png}`; bot(id).avatar = Date.now(); },
  remove_avatar: ({ bot: id }) => { delete images[id]; bot(id).avatar = null; },
  avatar: ({ bot: id }) => images[id],
  voices: () => ["Albert", "Samantha"],
  set_voice: ({ bot: id, voice, speed }) => { Object.assign(bot(id), { voice, speed }); },
  settings: () => structuredClone(mockSettings),
  set_settings: ({ settings }) => {
    if (!["system", "light", "dark"].includes(settings.appearance)) throw "Use system, light, or dark";
    Object.assign(mockSettings, settings);
    views.listening = settings.listening;
  },
  clear_history: () => { views.history = {}; },
  // Returns when the prompt is in the queue. The reply comes later, by mockReply.
  send_prompt: ({ bot: id, text }) => {
    if (!text.trim()) throw "Type a prompt first";
    if (window.mockSendError) throw window.mockSendError;
    (views.history[id] ??= []).push({ time: Math.floor(Date.now() / 1000), prompt: text.trim(), answer: "", choices: [], answered: 0 });
  },
  dictate: ({ bot: id, task }) => { if (!views.listening) throw "Wake names are paused. Click Paused in the top bar to listen again."; },
  copy_chat: ({ bot: id }) => { if (!views.history[id]?.length) throw "This chat is empty"; },
  open_link: () => {},
  open_url: ({ url }) => { if (!/^https?:\/\//.test(url)) throw "Crewdy opens only web links"; },
  copy_text: () => {},
  set_pinned: ({ bot: id, pinned }) => { bot(id).pinned = pinned; },
  set_hidden: ({ bot: id, hidden }) => { bot(id).hidden = hidden; },
  set_unread: ({ bot: id, unread }) => { bot(id).unread = unread; },
  set_primary: ({ bot: id }) => {
    const old = views.bots.find((a) => a.primary);
    if (old && old.id !== id) Object.assign(old, { primary: false, pinned: true });
    Object.assign(bot(id), { primary: true, hidden: false });
    const rank = (a) => (a.primary ? 0 : a.pinned ? 1 : 2);
    views.bots.sort((a, b) => rank(a) - rank(b));
  },
  delete_bot: ({ bot: id }) => {
    if (bot(id).primary) throw "Replace the primary bot before you delete it";
    views.bots = views.bots.filter((a) => a.id !== id);
    delete views.history[id];
    if (views.page === id) views.page = views.bots[0]?.id ?? "";
  },
  speak_text: () => {},
  about: () => ({ version: "0.2.0", data_folder: "/tmp/crewdy" }),
  quit_app: () => {},
};
window.__TAURI__ = {
  core: { invoke: async (cmd, args) => {
    calls.push([cmd, args]);
    if (!commands[cmd]) throw `unknown command ${cmd}`;
    return commands[cmd](args);
  } },
  event: { listen: async (name, callback) => { (listeners[name] ??= []).push(callback); } },
};
// Acts as the app: an event from Rust, or a wake word that opens a page.
window.mockEmit = (name, payload) => (listeners[name] ?? []).forEach((callback) => callback({ payload }));
window.mockWake = (bot) => { views.page = bot; mockEmit("changed"); };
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
