// Test double for the Tauri bridge, so the page renders in a plain browser. It follows the View in crates/protocol.
const COLORS = [["charcoal", "#322F2B"], ["moss", "#51592C"], ["terracotta", "#C05025"], ["lilac", "#B499CC"], ["oat", "#DEC19E"], ["espresso", "#574338"],
  ["slate", "#50667C"], ["cobalt", "#4767BC"], ["ice-blue", "#9BBFD7"], ["deep-teal", "#327871"], ["sage", "#8AA88B"], ["ochre", "#C69C46"],
  ["peach", "#E7A58E"], ["rose", "#BB7888"], ["berry", "#934862"], ["plum", "#765A91"]];
const newBot = (id, name, change = {}) => ({ id, name, color: "cobalt", harness: "claude", harness_name: "Claude Code", role: "", avatar: null, voice: null, speed: 1,
  name_problem: null, has_word: false, primary: false, pinned: false, hidden: false, unread: false, ...change });
const views = {
  page: "NOVA",
  bots: [newBot("NOVA", "Nova", { has_word: true }), newBot("GROK", "Grok", { color: "terracotta" })],
  colors: COLORS,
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
const mockSettings = { launch_at_login: false, menu_bar: true, appearance: "system", voice: null, speed: 1, speak_replies: true, listening: true, wake_sound: true, audit_days: 90, history_days: 0, learn_memories: true };
window.mockSettings = () => mockSettings;
const profiles = {};
let rules = [];
let memories = [];
let routines = [];
const memory = (id) => memories.find((item) => item.id === id);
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
const queueTurn = (chat, change) => { turnsOf(chat).push({ time: now(), status: openTurn(chat) ? "queued" : "working", ...change }); };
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
    const bots = views.bots.map(({ color, ...bot }) => {
      const first = bot.name[0].toUpperCase();
      const mascot = { letter: /[A-Z]/.test(first) ? first : "W", color, hex: COLORS.find(([name]) => name === color)[1] };
      const needs = views.approvals.filter((approval) => approval.bot === bot.id).length;
      const last = turnsOf(bot.id).filter((turn) => turn.status !== "note").at(-1);
      const state = needs ? "waiting" : openTurn(bot.id) ? "working" : last?.status === "interrupted" ? "interrupted" : "idle";
      return { ...bot, mascot, needs, state };
    });
    return structuredClone({ ...views, bots, history, needs: views.approvals.length, proposals: memories.filter((item) => !item.confirmed) });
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
    const { prompt, origin } = turnsOf(chat).find((turn) => turn.id === id);
    queueTurn(chat, { prompt, origin });
  },
  start_interview: ({ bot: id }) => queueTurn(id, { origin: "interview" }),
  set_mascot: ({ bot: id, color }) => {
    if (!COLORS.some(([name]) => name === color)) throw "Crewdy has no such color";
    Object.assign(bot(id), { color, avatar: null });
  },
  list_memories: ({ bot: id }) => structuredClone(memories.filter((item) => !id || !item.bot || item.bot === id)).reverse(),
  add_memory: ({ bot: id, text }) => { mockMemory({ bot: id, text }); },
  edit_memory: ({ id, text }) => { Object.assign(memory(id), { text, author: "you", confirmed: true }); },
  confirm_memory: ({ id }) => { memory(id).confirmed = true; },
  delete_memory: ({ id }) => { memories = memories.filter((item) => item.id !== id); },
  set_memory_off: ({ id, bot: from, off }) => { memory(id).off_for = [...memory(id).off_for.filter((item) => item !== from), ...(off ? [from] : [])]; },
  list_routines: ({ bot: id }) => structuredClone(routines.filter((item) => !id || item.bot === id)),
  save_routine: ({ routine }) => {
    if (routine.schedule.split(/\s+/).length !== 5) throw "A schedule has 5 fields: minute, hour, day, month, weekday. For example: 0 8 * * mon-fri";
    const old = routines.find((item) => item.id === routine.id);
    if (old) return Object.assign(old, routine).id;
    routines.push({ next: now() + 3600, last: 0, ...routine, id: (lastId += 1) });
    return lastId;
  },
  delete_routine: ({ id }) => { routines = routines.filter((item) => item.id !== id); },
  run_routine: ({ id }) => {
    const { bot: owner, instruction } = routines.find((item) => item.id === id);
    queueTurn(owner, { prompt: instruction, origin: `routine:${id}`, note: "You started it" });
  },
  routine_runs: ({ id }) => Object.keys(views.history).flatMap(turnsOf).filter((turn) => turn.origin === `routine:${id}`).reverse()
    .map((turn) => ({ turn: turn.id, routine: id, time: turn.time, status: turn.status, note: turn.note ?? "", result: turn.answer, error: turn.error })),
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
    queueTurn(id, { prompt: text.trim() });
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
    routines = routines.filter((item) => item.bot !== id);
    memories = memories.filter((item) => item.bot !== id);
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
// A memory from the person, or one that a bot saved or proposes.
window.mockMemory = (change) => {
  memories.push({ id: (lastId += 1), text: "", bot: null, author: "you", source: "", evidence: "", time: now(), confirmed: true, off_for: [], ...change });
  return lastId;
};
window.mockAudit = (rows) => { audit = rows; };
