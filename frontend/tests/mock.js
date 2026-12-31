// Test double for the Tauri bridge, so the page renders in a plain browser. It follows the View in crates/protocol.
const COLORS = [["charcoal", "#322F2B"], ["moss", "#51592C"], ["terracotta", "#C05025"], ["lilac", "#B499CC"], ["oat", "#DEC19E"], ["espresso", "#574338"],
  ["slate", "#50667C"], ["cobalt", "#4767BC"], ["ice-blue", "#9BBFD7"], ["deep-teal", "#327871"], ["sage", "#8AA88B"], ["ochre", "#C69C46"],
  ["peach", "#E7A58E"], ["rose", "#BB7888"], ["berry", "#934862"], ["plum", "#765A91"]];
const newBot = (id, name, change = {}) => ({ id, name, color: "cobalt", harness: "claude", harness_name: "Claude Code", role: "", model: "", effort: "", avatar: null, voice: null, speed: 1,
  name_problem: null, has_word: false, primary: false, pinned: false, hidden: false, unread: false, breaks_quiet: false, suggests: false, ...change });
const views = {
  page: "NOVA",
  bots: [newBot("NOVA", "Nova", { has_word: true }), newBot("GROK", "Grok", { color: "terracotta" })],
  chats: [],
  colors: COLORS,
  harnesses: [
    { id: "claude", name: "Claude Code", status: "ready", fix: "", version: "2.1.0" },
    { id: "codex", name: "Codex", status: "signed_out", fix: "Run codex login in a terminal, then check again.", version: "0.90.0" },
    { id: "antigravity", name: "Antigravity", status: "missing", fix: "Install Antigravity from antigravity.google, then check again.", version: "" }],
  models: true,
  voice: true,
  sentence: null,
  sentence_read: false,
  listening: true,
  lines: ["Say a bot’s name to talk", "Nova: What is on my calendar today", "No reply yet", "3 prompts this week"],
  history: { NOVA: [
    { harness: "Claude Code", model: "claude-opus-5-6", tokens: { input: 1200, output: 80 }, time: 1762880400, prompt: "What is the weather", answer: "Sunny and 18 degrees.", choices: [], answered: 1762880412 },
    { time: 1762884000, prompt: "What is on my calendar today", answer: "You have two meetings: design review at 10 and a call with Sam at 2.", choices: [], answered: 1762884019 } ] },
  approvals: [],
  away: false,
  back: null,
};
window.calls = [];
const mockSettings = { launch_at_login: false, menu_bar: true, appearance: "system", voice: null, speed: 1, speak_replies: true, listening: true, wake_sound: true, audit_days: 90, history_days: 0, learn_memories: true,
  quiet_from: "", quiet_to: "", spoken_per_hour: 6, stricter_away: false };
window.mockSettings = () => mockSettings;
const profiles = {};
let rules = [];
let memories = [];
let routines = [];
let tasks = [];
let pages = [];
let skills = [];
const PAGE_START = 400;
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
      error: "", origin: "user", harness: "", model: "", tokens: null, calls: [], attached: [], made: [] })) turn[key] ??= value;
  }
  return list;
}
const chatOf = (id) => views.chats.find((chat) => chat.id === id);
const leadOf = (id) => chatOf(id)?.bots[0] ?? id;
const openTurn = (chat, owner) => turnsOf(chat).find((turn) => isOpen(turn) && turn.status !== "queued" && (!owner || turn.bot === owner));
const queueTurn = (chat, change) => {
  const owner = change.bot ?? leadOf(chat);
  turnsOf(chat).push({ time: now(), bot: owner, status: openTurn(chat, owner) ? "queued" : "working", ...change });
};
// A bot does one turn at a time, so its next one in the queue starts when a turn ends.
function endTurn(chat, change) {
  const turn = Object.assign(openTurn(chat, change.bot), { answered: now(), ...change });
  views.approvals = views.approvals.filter((approval) => approval.exchange !== turn.id);
  const next = turnsOf(chat).find((item) => item.status === "queued" && item.bot === turn.bot);
  if (next) next.status = "working";
}
// The bots that a prompt goes to: each @name in a chat, or its lead bot.
function targetsOf(chat, text) {
  if (!chatOf(chat)) return [chat];
  const named = chatOf(chat).bots.filter((id) => new RegExp(`@${bot(id).name}\\b`, "i").test(text));
  return named.length ? named : [leadOf(chat)];
}
// The skill that a prompt runs, with the errors of the core. A slash and any other word is plain text.
function checkSkill(text, owner) {
  const skill = skills.find((item) => item.name === text.match(/^\/(\S+)/)?.[1]);
  if (skill && !skill.on) throw `The skill ${skill.name} is off. Turn it on in Skills first.`;
  if (skill?.bots.length && !skill.bots.includes(owner)) throw `This bot cannot use the skill ${skill.name}`;
}
const pageById = (id) => {
  const page = pages.find((item) => item.id === id);
  if (!page) throw "Crewdy has no such page";
  return page;
};
const plainPage = ({ versions, ...page }) => structuredClone(page);
function changePage(page, title, body) {
  Object.assign(page, { title, body, revision: page.revision + 1, updated: now() });
  page.versions.unshift(plainPage(page));
  return page.revision;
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
  Object.assign(bot(id) ?? chatOf(id), { name, has_word: true, ...(bot(id) ? { name_problem: null } : {}) });
  return name;
}
const commands = {
  view: () => {
    const history = {};
    for (const { id } of [...views.bots, ...views.chats]) {
      const all = turnsOf(id).filter((turn) => turn.status !== "quiet");
      history[id] = id === views.page ? all.slice(-PAGE) : all.filter((turn) => turn.status !== "note").slice(-1);
    }
    const waits = [...views.approvals, ...tasks.filter((task) => task.state === "needs_input")];
    const stateOf = (mine, turns) => {
      const last = turns.filter((turn) => turn.status !== "note").at(-1);
      return mine.length ? "waiting" : turns.some((turn) => isOpen(turn) && turn.status !== "queued") ? "working" : last?.status === "interrupted" ? "interrupted" : "idle";
    };
    const bots = views.bots.map(({ color, ...bot }) => {
      const first = bot.name[0].toUpperCase();
      const mascot = { letter: /[A-Z]/.test(first) ? first : "W", color, hex: COLORS.find(([name]) => name === color)[1] };
      const turns = Object.keys(views.history).filter((chat) => !chat.includes("~side~")).flatMap(turnsOf).filter((turn) => turn.bot === bot.id);
      return { ...bot, mascot, needs: waits.filter((item) => item.bot === bot.id).length, state: stateOf(views.approvals.filter((item) => item.bot === bot.id), turns) };
    });
    const chats = views.chats.map((chat) => ({ ...chat, needs: waits.filter((item) => item.chat === chat.id).length,
      state: stateOf(views.approvals.filter((item) => item.chat === chat.id), turnsOf(chat.id)) }));
    return structuredClone({ ...views, bots, chats, history, needs: waits.length, proposals: memories.filter((item) => !item.confirmed) });
  },
  check_harnesses: async () => { await wait(20); return structuredClone(views.harnesses); },
  history_page: ({ chat, before }) => structuredClone(turnsOf(chat).filter((turn) => !before || turn.id < before).slice(-PAGE)),
  search_history: ({ text }) => {
    const find = text.toLowerCase();
    return [...views.bots, ...views.chats].flatMap(({ id }) => turnsOf(id).flatMap((turn) => {
      const line = [turn.prompt, turn.answer].find((part) => part.toLowerCase().includes(find));
      return line ? [{ id: turn.id, chat: id, bot: turn.bot, time: turn.time, line }] : [];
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
  save_chat: ({ chat }) => {
    const name = chat.name.trim();
    if (!name || name.length > 40) throw "Use 1 to 40 characters for the name";
    if (chat.bots.length < (chat.kind === "group" ? 2 : 1)) throw `Choose ${chat.kind === "group" ? 2 : 1} to 8 bots`;
    const same = (item) => item.id !== chat.id && item.name.toLowerCase() === name.toLowerCase();
    if (views.bots.some(same)) throw `A bot already uses the name ${name}`;
    if (views.chats.some(same)) throw `A chat already uses the name ${name}`;
    const { icon, purpose, bots, kind } = chat;
    const old = chatOf(chat.id);
    if (old) return Object.assign(old, { icon, purpose, bots, name, has_word: old.has_word && old.name === name }).id;
    const id = `chat-${(lastId += 1)}`;
    views.chats.push({ id, kind, name, icon, purpose, bots, archived: false, unread: false, has_word: false });
    views.page = id;
    if (kind === "channel") queueTurn(id, { origin: "hello" });
    return id;
  },
  archive_chat: ({ chat, archived }) => { chatOf(chat).archived = archived; },
  remove_chat: ({ chat }) => {
    views.chats = views.chats.filter((item) => item.id !== chat);
    delete views.history[chat];
    if (views.page === chat) views.page = views.bots[0]?.id ?? "";
  },
  list_tasks: () => structuredClone([...tasks].sort((a, b) => (a.state === "resolved") - (b.state === "resolved") || b.updated - a.updated || b.id - a.id)),
  resolve_task: ({ id, resolved }) => { Object.assign(tasks.find((task) => task.id === id), { state: resolved ? "resolved" : "review", updated: now() }); },
  list_pages: ({ bot: id }) => pages.filter((page) => !id || page.bot === id).sort((a, b) => b.updated - a.updated || b.id - a.id)
    .map((page) => ({ ...plainPage(page), body: page.body.slice(0, PAGE_START) })),
  read_page: ({ id }) => plainPage(pageById(id)),
  save_page: ({ id, title, body, revision }) => {
    const page = pageById(id);
    if (!title.trim()) throw "Use 1 to 120 characters for the title";
    if (page.revision !== revision) throw `This page changed after revision ${revision}. Read it again, then make your change.`;
    return changePage(page, title.trim(), body);
  },
  page_versions: ({ id }) => structuredClone(pageById(id).versions),
  delete_page: ({ id }) => { pages = pages.filter((page) => page.id !== id); },
  list_skills: () => structuredClone(skills).sort((a, b) => a.name.localeCompare(b.name)),
  save_skill: ({ skill }) => {
    if (!/^[a-z0-9][a-z0-9-]{1,39}$/.test(skill.name)) throw "Use 2 to 40 lowercase letters, digits, and hyphens for the name";
    skills = [...skills.filter((item) => item.name !== skill.name), skill];
  },
  delete_skill: ({ name }) => { skills = skills.filter((item) => item.name !== name); },
  set_breaks_quiet: ({ bot: id, on }) => { bot(id).breaks_quiet = on; },
  stop_turn: ({ chat }) => {
    while (openTurn(chat)) endTurn(chat, { status: "interrupted", error: "You stopped this turn" });
    for (const turn of turnsOf(chat)) if (isOpen(turn)) Object.assign(turn, { status: "interrupted", error: "You stopped this turn before it started" });
  },
  retry: ({ turn: id }) => {
    const chat = Object.keys(views.history).find((key) => turnsOf(key).some((turn) => turn.id === id));
    const { bot: owner, prompt, origin } = turnsOf(chat).find((turn) => turn.id === id);
    queueTurn(chat, { bot: owner, prompt, origin });
    for (const task of tasks) if (task.turn === id && task.state === "failed") Object.assign(task, { state: "working", turn: turnsOf(chat).at(-1).id, can_retry: false });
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
    if (routine.at && routine.schedule) throw "Use a schedule or one date, and not both";
    if (!routine.at && routine.schedule.split(/\s+/).length !== 5) throw "A schedule has 5 fields: minute, hour, day, month, weekday. For example: 0 8 * * mon-fri";
    if (routine.kind === "tracker" && !/^https?:\/\//.test(routine.url)) throw "Use an address that starts with https:// or http://";
    const old = routines.find((item) => item.id === routine.id);
    if (old) return Object.assign(old, routine).id;
    routines.push({ next: now() + 3600, last: 0, kind: "routine", url: "", level: "notice", problem: "", at: "", quiet: false, ...routine, ...(routine.at ? { next: Math.floor(new Date(routine.at.replace(" ", "T")) / 1000) } : {}), id: (lastId += 1) });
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
  open_page: ({ bot: id }) => { if (id) views.page = id; },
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
    Object.assign(bot(id), { harness, harness_name: found.name, model: "", effort: "" });
  },
  teach_wake_name: teach,
  record_sentence: async () => {
    const run = (training = { cancelled: false });
    for (const take of [1, 2]) {
      mockEmit("training", take);
      await wait(window.mockTakeMs ?? 40);
      if (run.cancelled) throw "Cancelled";
    }
    if (window.mockSentenceError) throw window.mockSentenceError;
    views.sentence_read = true;
    return null;
  },
  stop_teaching: () => { if (training) training.cancelled = true; },
  set_avatar: ({ bot: id, png }) => { images[id] = `data:image/png;base64,${png}`; bot(id).avatar = Date.now(); },
  remove_avatar: ({ bot: id }) => { delete images[id]; bot(id).avatar = null; },
  avatar: ({ bot: id }) => images[id],
  voices: () => ["Albert", "Samantha"],
  set_voice: ({ bot: id, voice, speed }) => { Object.assign(bot(id), { voice, speed }); },
  settings: () => structuredClone(mockSettings),
  set_settings: ({ settings }) => {
    if (!["system", "light", "dark"].includes(settings.appearance)) throw "Use system, light, or dark";
    if (!settings.quiet_from !== !settings.quiet_to) throw "Use a start and an end such as 22:00 and 07:00 for quiet hours";
    Object.assign(mockSettings, settings);
    views.listening = settings.listening;
  },
  clear_history: () => { views.history = {}; },
  // Returns when the prompt is in the queue. The reply comes later, by mockReply.
  send_prompt: ({ bot: id, text, files, again }) => {
    if (!text.trim() && !files && !again) throw "Type a prompt first";
    if (window.mockSendError) throw window.mockSendError;
    const owners = targetsOf(id, text);
    for (const owner of owners) checkSkill(text, owner);
    if (chatOf(id)) chatOf(id).archived = false;
    for (const owner of owners) {
      queueTurn(id, { bot: owner, prompt: text.trim(), attached: attachedFiles(owner, files, again) });
      for (const task of tasks) if (task.bot === owner && task.chat === id && task.state === "needs_input") Object.assign(task, { state: "working", updated: now() });
    }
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
    tasks = tasks.filter((item) => item.bot !== id);
    for (const page of pages) if (page.bot === id) page.bot = "";
    for (const chat of views.chats) chat.bots = chat.bots.filter((item) => item !== id);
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
  if (openTurn(id, change.bot)) endTurn(id, { answer, choices, status: "done", ...change });
  else turnsOf(id).push({ bot: leadOf(id), time: now(), prompt: "", answer, choices, answered: now(), status: "done", origin: "bot", ...change });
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
  mockTool(chat, { name: change.tool ?? "Shell", input: change.input ?? command });
  const turn = openTurn(chat);
  turn.status = "waiting";
  views.approvals.push({ id: `ask-${(lastId += 1)}`, warnings: [], fields: [], chat, bot: turn.bot, exchange: turn.id, tool: "Shell", title: "Run a command", detail: command, sensitive: null, rule: change.sensitive ? null : `Shell: ${command}`, created: now(), expires: now() + 600, ...change });
  mockEmit("changed");
};
window.mockFail = (chat, error, status = "failed") => { endTurn(chat, { status, error }); mockEmit("changed"); };
// A memory from the person, or one that a bot saved or proposes.
window.mockMemory = (change) => {
  memories.push({ id: (lastId += 1), text: "", bot: null, author: "you", source: "", evidence: "", time: now(), confirmed: true, off_for: [], ...change });
  return lastId;
};
// A group or a channel, a task, a page, and a skill that is there already. Each one returns its ID or its name.
window.mockChat = (change) => {
  const id = `chat-${(lastId += 1)}`;
  views.chats.push({ id, kind: "group", name: "", icon: "", purpose: "", bots: [], archived: false, unread: false, has_word: false, ...change });
  mockEmit("changed");
  return id;
};
window.mockTask = (change) => {
  const task = { id: (lastId += 1), bot: "NOVA", turn: 0, title: "", state: "working", message: "", can_retry: false, created: now(), updated: now(), ...change };
  tasks.push({ chat: task.bot, ...task });
  mockEmit("changed");
  return task.id;
};
window.mockPage = (change) => {
  const page = { id: (lastId += 1), bot: "NOVA", title: "", kind: "doc", body: "", revision: 1, updated: now(), ...change };
  pages.push({ ...page, versions: [page] });
  mockEmit("changed");
  return page.id;
};
// The bot changes a page while the window shows it.
window.mockPageChange = (id, title, body) => { changePage(pageById(id), title, body); mockEmit("changed"); };
window.mockSkill = (change) => { skills.push({ name: "", description: "", instructions: "Do it", bots: [], on: true, ...change }); };
window.mockAudit = (rows) => { audit = rows; };
