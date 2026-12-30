// Test double for the Tauri bridge, so the page renders in a plain browser. It follows the View in crates/protocol.
const newBot = (id, name, change = {}) => ({ id, name, harness: "claude", harness_name: "Claude Code", role: "", avatar: null, voice: null, speed: 1,
  name_problem: null, has_word: false, primary: false, pinned: false, hidden: false, unread: false, ...change });
const views = {
  page: "NOVA",
  bots: [newBot("NOVA", "Nova", { has_word: true }), newBot("GROK", "Grok")],
  harnesses: [
    { id: "claude", name: "Claude Code", status: "ready", fix: "", version: "2.1.0" },
    { id: "codex", name: "Codex", status: "signed_out", fix: "Run codex login in a terminal, then check again.", version: "0.90.0" },
    { id: "antigravity", name: "Antigravity", status: "missing", fix: "Install Antigravity from antigravity.google, then check again.", version: "" }],
  models: true,
  voice: true,
  listening: true,
  lines: ["Waiting for Nova", "Nova: What is on my calendar today", "No reply yet", "3 prompts this week"],
  history: { NOVA: [
    { harness: "Claude Code", model: "claude-opus-5-6", tokens: { input: 1200, output: 80 }, time: 1762880400, prompt: "What is the weather", answer: "Sunny and 18 degrees.", choices: [], answered: 1762880412 },
    { time: 1762884000, prompt: "What is on my calendar today", answer: "You have two meetings: design review at 10 and a call with Sam at 2.", choices: [], answered: 1762884019 } ] },
  approvals: [],
};
window.calls = [];
const mockSettings = { launch_at_login: false, menu_bar: true, appearance: "system", voice: null, speed: 1, speak_replies: true, listening: true, wake_sound: true, audit_days: 90, history_days: 0 };
window.mockSettings = () => mockSettings;
const profiles = {};
let rules = [];
let audit = [];
let lastId = 0;
const PAGE = 100;
const now = () => Math.floor(Date.now() / 1000);
const OPEN = ["queued", "working", "waiting", "paused"];
const isOpen = (turn) => OPEN.includes(turn.status);
// Fills what a test left out, as the serde defaults do in Rust. An exchange with no answer is at work.
function turnsOf(chat) {
  const list = (views.history[chat] ??= []);
  for (const turn of list) {
    turn.id ??= (lastId += 1);
    for (const [key, value] of Object.entries({ bot: chat, prompt: "", answer: "", choices: [], answered: 0, status: turn.answer ? "done" : "working",
      error: "", origin: "user", harness: "", model: "", tokens: null, calls: [] })) turn[key] ??= value;
  }
  return list;
}
const openTurn = (chat) => turnsOf(chat).find((turn) => isOpen(turn) && turn.status !== "queued");
// A bot does one turn at a time, so the next one in the queue starts when a turn ends.
function endTurn(chat, change) {
  Object.assign(openTurn(chat), { answered: now(), ...change });
  views.approvals = views.approvals.filter((approval) => approval.chat !== chat);
  const next = turnsOf(chat).find((turn) => turn.status === "queued");
  if (next) next.status = "working";
}
const log = (kind, bot, call, result, who) => { audit.unshift({ id: audit.length + 1, time: now(), bot, tool: call.name, kind, input: call.input, result, who }); };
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
  view: () => {
    const history = {};
    for (const { id } of views.bots) {
      const all = turnsOf(id);
      history[id] = id === views.page ? all.slice(-PAGE) : all.filter((turn) => turn.status !== "note").slice(-1);
    }
    const bots = views.bots.map((bot) => {
      const needs = views.approvals.filter((approval) => approval.bot === bot.id).length;
      const last = turnsOf(bot.id).filter((turn) => turn.status !== "note").at(-1);
      const state = needs ? "waiting" : openTurn(bot.id) ? "working" : last?.status === "interrupted" ? "interrupted" : "idle";
      return { ...bot, needs, state };
    });
    return structuredClone({ ...views, bots, history, needs: views.approvals.length });
  },
  check_harnesses: async () => { await wait(20); return structuredClone(views.harnesses); },
  history_page: ({ chat, before }) => structuredClone(turnsOf(chat).filter((turn) => turn.id < before).slice(-PAGE)),
  search_history: ({ text }) => {
    const find = text.toLowerCase();
    return views.bots.flatMap(({ id }) => turnsOf(id).flatMap((turn) => {
      const line = [turn.prompt, turn.answer].find((part) => part.toLowerCase().includes(find));
      return line ? [{ id: turn.id, chat: id, bot: id, time: turn.time, line }] : [];
    })).reverse().slice(0, 50);
  },
  export_chat: () => "/Users/me/Downloads/Nova chat.md",
  delete_chat: ({ bot: id }) => { views.history[id] = []; },
  bot_profile: ({ bot: id }) => profiles[id] ?? { role: "", instructions: "" },
  set_bot_profile: ({ bot: id, role, instructions }) => {
    if (window.mockProfileError) throw window.mockProfileError;
    profiles[id] = { role, instructions };
    bot(id).role = role;
  },
  stop_turn: ({ chat }) => {
    if (openTurn(chat)) endTurn(chat, { status: "interrupted", error: "You stopped this turn" });
    for (const turn of turnsOf(chat)) if (isOpen(turn)) Object.assign(turn, { status: "interrupted", error: "You stopped this turn before it started" });
  },
  retry: ({ turn: id }) => {
    const chat = Object.keys(views.history).find((key) => turnsOf(key).some((turn) => turn.id === id));
    commands.send_prompt({ bot: chat, text: turnsOf(chat).find((turn) => turn.id === id).prompt });
  },
  decide_approval: ({ id, decision }) => {
    const approval = views.approvals.find((item) => item.id === id);
    if (!approval) throw "This request ended already";
    if (!approval.rule && decision === "always") throw "This needs a click each time";
    views.approvals = views.approvals.filter((item) => item !== approval);
    const turn = openTurn(approval.chat);
    const call = turn.calls.at(-1);
    turn.status = "working";
    Object.assign(call, { who: "you", ...(decision === "refuse" ? { status: "refused", output: "refused" } : {}) });
    log("decision", approval.bot, call, decision === "refuse" ? "refused" : "allowed", "you");
    if (decision === "always") commands.set_rule({ bot: approval.bot, tool: approval.rule, level: "allow" });
  },
  list_rules: ({ bot: id }) => structuredClone(rules.filter((rule) => !id || rule.bot === id)),
  set_rule: ({ bot: id, tool, level }) => {
    const old = rules.find((rule) => rule.bot === id && rule.tool === tool);
    if (old) old.level = level;
    else rules.push({ id: (lastId += 1), bot: id, tool, level, created: now() });
  },
  remove_rule: ({ id }) => { rules = rules.filter((rule) => rule.id !== id); },
  audit_page: ({ bot: id, tool, before }) => structuredClone(audit.filter((line) => (!id || line.bot === id) && (!tool || line.tool === tool) && (!before || line.id < before)).slice(0, PAGE)),
  export_audit: () => "/Users/me/Downloads/Crewdy activity log.csv",
  open_page: ({ bot: id }) => { views.page = id; },
  add_bot: ({ name, harness }) => {
    const clean = name.trim();
    if (!NAME.test(clean)) throw "Use 2 to 20 English letters and spaces";
    if (views.bots.some((a) => a.name.toLowerCase() === clean.toLowerCase())) throw `A bot named ${clean} exists. Choose another name.`;
    if (!views.harnesses.some((h) => h.id === harness)) throw "Choose an agent";
    made += 1;
    const id = `BOT${made}`;
    views.bots.push(newBot(id, clean, { harness, harness_name: views.harnesses.find((h) => h.id === harness).name }));
    return id;
  },
  set_harness: ({ bot: id, harness }) => {
    const found = views.harnesses.find((h) => h.id === harness);
    if (!found) throw "Crewdy does not know this agent";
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
    turnsOf(id).push({ time: now(), prompt: text.trim(), status: openTurn(id) ? "queued" : "working" });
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
// Acts as a bot reply, with choices when the bot asks a question. With no prompt at work, the bot speaks first.
window.mockReply = (id, answer, choices = [], change = {}) => {
  if (openTurn(id)) endTurn(id, { answer, choices, status: "done", ...change });
  else turnsOf(id).push({ time: now(), prompt: "", answer, choices, answered: now(), status: "done", origin: "bot", ...change });
  mockEmit("changed");
};
// Acts as an agent at work: the text so far, a tool with its state, a question for the person, and a turn that fails.
window.mockStream = (chat, text) => mockEmit("stream", { chat, id: openTurn(chat).id, text });
window.mockTool = (chat, call) => {
  const { calls } = openTurn(chat);
  const old = calls.find((item) => item.id === call.id);
  if (old) Object.assign(old, call);
  else calls.push({ id: `call-${calls.length + 1}`, name: "Shell", input: "", output: "", status: "running", who: "", ...call });
  const made = old ?? calls.at(-1);
  if (made.status !== "running") log("result", chat, made, made.status === "done" ? "done" : `${made.status}: ${made.output}`, made.who);
  mockEmit("changed");
};
window.mockAsk = (chat, command, change = {}) => {
  mockTool(chat, { name: "Shell", input: command });
  const turn = openTurn(chat);
  turn.status = "waiting";
  views.approvals.push({ id: `ask-${(lastId += 1)}`, chat, bot: chat, exchange: turn.id, tool: "Shell", title: "Run a command", detail: command, sensitive: null, rule: change.sensitive ? null : `Shell: ${command}`, created: now(), expires: now() + 600, ...change });
  mockEmit("changed");
};
window.mockFail = (chat, error, status = "failed") => { endTurn(chat, { status, error }); mockEmit("changed"); };
window.mockAudit = (rows) => { audit = rows; };
