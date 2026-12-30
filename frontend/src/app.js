// Commands and events go through the Crewdy server (bridge.js). Tests with mock.js use window.__TAURI__.
const { invoke, listen } = window.crewdyBridge ?? { invoke: window.__TAURI__.core.invoke, listen: window.__TAURI__.event.listen };

const REFRESH_MS = 3000;
const PHOTO_SIZE = 256;
const TAKES = 5;
const TOAST_MS = 2500;
// A line with a file path takes longer to read.
const TOAST_PATH_MS = 7000;
const STATUS = 0;
const CHAT_MIN = 360;
const KEY_STEP = 16;
// Drag a panel below this width and it collapses, like the side panels in Grok, Claude, and Codex.
const COLLAPSE_BELOW = 140;
// The sidebar is at least 260 px, so Search and Add fit beside the window buttons, Toggle, Back, and Forward.
// The sidebar collapses to a rail of bot icons and never closes, so every bot stays one click away.
const PANELS = {
  sidebar: { min: 260, max: 420, start: 280, edge: "right", collapsed: "sidebar-rail", variable: "--sidebar-width", rail: true },
  details: { min: 280, max: 560, start: 360, edge: "left", collapsed: "no-details", variable: "--details-width", rail: false },
};

// The view has this many turns of the open chat, and history_page gives this many more.
const PAGE_SIZE = 100;
// A turn in one of these states can still change.
const OPEN_STATES = ["queued", "working", "waiting", "paused"];

let view = null;
let shown = "";

function element(tag, props = {}, ...children) {
  const { dataset, ...rest } = props;
  const node = Object.assign(document.createElement(tag), rest);
  // dataset is read-only on a node, so its keys go in one by one.
  if (dataset) Object.assign(node.dataset, dataset);
  node.append(...children);
  return node;
}

// An avatar loads once for each change, then stays in memory. avatar is the time of the last change.
const photos = new Map();

function photoOf(assistant) {
  const version = assistant.avatar;
  if (!version) return null;
  const photo = photos.get(assistant.id);
  if (photo?.version === version) return photo.url;
  if (photo?.loading !== version) {
    photos.set(assistant.id, { ...photo, loading: version });
    invoke("avatar", { bot: assistant.id })
      .then((url) => { photos.set(assistant.id, { version, url }); redraw(); })
      .catch(() => photos.delete(assistant.id));
  }
  return photo?.url ?? null;
}

// A redraw makes the image again. A sync decode shows it in the same frame, so it does not blink.
function mascotImage(letter, color) {
  return element("img", { className: "mascot", src: `brand/mascot/${letter}/${color}.webp`, alt: "", decoding: "sync", draggable: false });
}

// The mascot of the bot, or the photo that the person chose.
function avatar(assistant, size = "") {
  const url = photoOf(assistant);
  const { letter, color, hex } = assistant.mascot;
  const node = element("span", { className: `avatar ${size}` }, url ? element("img", { src: url, alt: "" }) : mascotImage(letter, color));
  node.style.setProperty("--tint", hex);
  return node;
}

// The turns of the open chat: the newest ones from the view, and the older ones that the person scrolled to.
const log = { chat: null, turns: [], complete: true, loading: null };

// A turn that the person did not type has another origin.
const ROUTINE = "routine:";
const isRoutine = (turn) => turn.origin.startsWith(ROUTINE);
const isInterview = (turn) => turn?.origin === "interview";
// An interview that stopped is over, and the chat does not show it.
const isShown = (turn) => !(isInterview(turn) && turn.status === "interrupted");

function mergeLog() {
  const page = view.history[view.page] ?? [];
  const fresh = page.filter(isShown);
  if (log.chat !== view.page) Object.assign(log, { chat: view.page, turns: [], loading: null });
  const known = log.turns.at(-1)?.id ?? -1;
  // Fewer turns than a page is the whole chat. A gap to the known turns means that the older ones must load again.
  const older = page.length < PAGE_SIZE || known < fresh[0].id ? [] : log.turns.filter((turn) => turn.id < fresh[0].id);
  log.complete = page.length < PAGE_SIZE || (older.length > 0 && log.complete);
  log.turns = [...older, ...fresh];
}

function historyOf(assistant) {
  return assistant.id === log.chat ? log.turns : (view.history[assistant.id] ?? []).filter(isShown);
}

const isNote = (turn) => turn.status === "note";
const isOpen = (turn) => OPEN_STATES.includes(turn?.status);

function lastTurn(assistant) {
  return historyOf(assistant).findLast((turn) => !isNote(turn));
}

function lastTime(assistant) {
  const turn = lastTurn(assistant);
  return turn ? Math.max(turn.time, turn.answered ?? 0) : 0;
}

function preview(assistant) {
  if (assistant.needs) return "Needs your approval";
  const turn = lastTurn(assistant);
  if (!turn) return "No messages yet";
  if (turn.error && !isOpen(turn)) return turn.error;
  const asked = askedText(turn);
  return (isOpen(turn) ? asked || turn.answer : turn.answer || asked) || "No messages yet";
}

// What started a turn: the words of the person, or the name of the routine.
function askedText(turn) {
  return isRoutine(turn) ? routineLabel(turn) : turn.prompt;
}

function toast(text, ms = TOAST_MS) {
  const node = document.getElementById("toast");
  node.textContent = text;
  node.hidden = false;
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => { node.hidden = true; }, ms);
}

// The avatar with its marks: a star on the primary bot, a dot on a bot with an unread reply, and the approvals that wait.
function markedAvatar(assistant, size = "") {
  return element("span", { className: "avatar-wrap" }, avatar(assistant, size),
    assistant.primary ? element("span", { className: "badge star", title: "Primary bot", ariaLabel: "Primary bot" }, "★") : "",
    assistant.needs ? element("span", { className: "badge needs", title: "Needs your approval", ariaLabel: "Needs your approval" }, String(assistant.needs))
      : assistant.unread ? element("span", { className: "badge unread", ariaLabel: "Unread" }) : "");
}

// A span, not a button, because the row is a button. Keyboard users open the same menu with the context menu key.
function moreButton(assistant) {
  const more = element("span", { className: "more", title: "More", ariaHidden: "true" });
  more.innerHTML = '<svg viewBox="0 0 20 20"><circle cx="5" cy="10" r="1.5"/><circle cx="10" cy="10" r="1.5"/><circle cx="15" cy="10" r="1.5"/></svg>';
  more.addEventListener("click", (event) => {
    event.stopPropagation();
    const box = more.getBoundingClientRect();
    botMenu({ preventDefault() {}, clientX: box.left, clientY: box.bottom + 4 }, assistant);
  });
  return more;
}

function sidebarButton(assistant, kind) {
  const label = `${assistant.name}${assistant.primary ? ", primary bot" : ""}${assistant.needs ? ", needs your approval" : ""}${assistant.unread ? ", unread" : ""}`;
  const button = kind === "tile"
    ? element("button", { type: "button", className: "tile", ariaLabel: label },
        markedAvatar(assistant, "tile-size"), element("p", { className: "name" }, assistant.name))
    : element("button", { type: "button", className: `row${assistant.unread ? " is-unread" : ""}`, ariaLabel: label },
        markedAvatar(assistant),
        element("span", { className: "text" },
          element("span", { className: "row-head" },
            element("p", { className: "name" }, assistant.name),
            lastTime(assistant) ? element("span", { className: "age" }, age(lastTime(assistant))) : ""),
          element("p", { className: "preview" }, preview(assistant))),
        moreButton(assistant));
  button.dataset.bot = assistant.id;
  if (assistant.id === view.page) button.setAttribute("aria-current", "page");
  button.addEventListener("click", () => openPage(assistant.id));
  button.addEventListener("contextmenu", (event) => botMenu(event, assistant));
  button.addEventListener("mouseenter", () => { hoverTimer = setTimeout(() => showHoverCard(button, assistant), HOVER_DELAY_MS); });
  button.addEventListener("mouseleave", hideHoverCard);
  button.addEventListener("focus", () => showHoverCard(button, assistant));
  button.addEventListener("blur", hideHoverCard);
  return button;
}

// The order that ⌘1–9 and ⌥↑/⌥↓ follow: what the sidebar shows, top to bottom.
function sidebarBots() {
  return (view?.bots ?? []).filter((assistant) => !assistant.hidden);
}

// Each refresh builds a region again. These two helpers find the focused control again by a key,
// so a refresh never drops the keyboard focus or the caret.
const FOCUSABLE = "button, input, select, textarea, a[href], [tabindex]";

function focusKey(node) {
  const own = node.dataset.key ?? (node.dataset.bot ? `bot:${node.dataset.bot}` : null)
    ?? (node.id || `${node.tagName}|${node.getAttribute("aria-label") ?? ""}|${node.getAttribute("title") ?? ""}|${node.textContent.trim().slice(0, 40)}`);
  const scope = node.parentElement?.closest("[data-key]");
  return scope ? `${scope.dataset.key}/${own}` : own;
}

function keepFocus(region, render) {
  const active = document.activeElement;
  if (!active || active === region || !region.contains(active)) return render();
  const key = focusKey(active);
  const caret = typeof active.selectionStart === "number" ? [active.selectionStart, active.selectionEnd] : null;
  render();
  if (region.contains(active)) return;
  const match = [...region.querySelectorAll(FOCUSABLE)].find((node) => focusKey(node) === key);
  if (!match) return;
  match.focus({ preventScroll: true });
  if (caret && typeof match.setSelectionRange === "function") match.setSelectionRange(...caret);
}

let hiddenOpen = load("hidden-open") === "true";

function renderSidebar() {
  hideHoverCard();
  const shown = sidebarBots();
  const top = shown.filter((a) => a.primary || a.pinned);
  const rest = shown.filter((a) => !a.primary && !a.pinned);
  const hidden = view.bots.filter((a) => a.hidden);
  const nodes = [];
  if (top.length) nodes.push(element("div", { className: "pins", role: "group", ariaLabel: "Pinned bots" }, ...top.map((a) => sidebarButton(a, "tile"))));
  if (top.length && rest.length) nodes.push(element("hr", { className: "rail-divider" }));
  nodes.push(...rest.map((a) => sidebarButton(a, "row")));
  if (!view.bots.length) nodes.push(addFirstButton());
  if (hidden.length) {
    const head = element("button", { type: "button", className: "section-head", ariaExpanded: String(hiddenOpen), dataset: { key: "hidden-head" } },
      element("span", {}, "Hidden Bots"), element("span", { className: "count" }, String(hidden.length)));
    head.addEventListener("click", () => { hiddenOpen = !hiddenOpen; save("hidden-open", String(hiddenOpen)); renderSidebar(); });
    nodes.push(head);
    if (hiddenOpen) nodes.push(...hidden.map((a) => sidebarButton(a, "row")));
  }
  const list = document.getElementById("assistants");
  keepFocus(list, () => list.replaceChildren(...nodes));
  document.getElementById("status").textContent = view.lines[STATUS];
  document.getElementById("crew-size").textContent = crewSize(view.bots.length);
}

const PLUS = '<svg viewBox="0 0 24 24"><path d="M12 5v14M5 12h14"/></svg>';

// With no bots, the sidebar shows one row that starts the add-bot flow, in the place of a bot.
function addFirstButton() {
  const icon = element("span", { className: "avatar add-avatar", ariaHidden: "true" });
  icon.innerHTML = PLUS;
  const button = element("button", { type: "button", className: "row add-first", ariaLabel: "Add your first bot" }, icon,
    element("span", { className: "text" },
      element("p", { className: "name" }, "Add your first bot"),
      element("p", { className: "preview" }, "Give it a name and teach the name")));
  button.addEventListener("click", () => openAddBot());
  return button;
}

// The hover card: the bot and its last message, for the pinned tiles and the icon rail, where rows show no preview.
const hoverCard = document.getElementById("hover-card");

// A short delay, as macOS tooltips have, so a pass of the pointer over the sidebar opens no card.
const HOVER_DELAY_MS = 350;
let hoverTimer = 0;

function showHoverCard(button, assistant) {
  const railOrTile = button.classList.contains("tile") || document.body.classList.contains("sidebar-rail");
  if (!railOrTile || !button.isConnected) return;
  hoverCard.replaceChildren(
    element("p", { className: "hover-head" }, avatar(assistant, "small"), element("span", {}, assistant.name)),
    element("p", { className: "hover-text" }, preview(assistant)));
  hoverCard.hidden = false;
  const box = button.getBoundingClientRect();
  const card = hoverCard.getBoundingClientRect();
  // Beside the sidebar, so the card never covers the next tile.
  const left = document.querySelector(".sidebar").getBoundingClientRect().right + 8;
  const top = box.top + box.height / 2 - card.height / 2;
  hoverCard.style.left = `${Math.min(left, innerWidth - card.width - 8)}px`;
  // Under the top bar, so the card never covers Back and Forward.
  const below = document.querySelector(".columns").getBoundingClientRect().top + 8;
  hoverCard.style.top = `${Math.max(below, Math.min(top, innerHeight - card.height - 8))}px`;
}

function hideHoverCard() {
  clearTimeout(hoverTimer);
  hoverCard.hidden = true;
}

// A new time label shows when the day changes or after a gap of this length, as in Messages.
const TIME_GAP_S = 60 * 60;
const CHOICE_KEYS = ["A", "B", "C", "D"];
const PROMPT_LINES = 8;
const drafts = new Map();
let chatBot = null;
let sending = false;

function duration(seconds) {
  if (seconds < 60) return `${Math.max(1, seconds)}s`;
  if (seconds < 3600) return `${Math.round(seconds / 60)} min`;
  return `${Math.round(seconds / 3600)} h`;
}

// The short age of the last message in a sidebar row, as in Messages and T3 Code.
function age(seconds) {
  const gone = Math.max(0, Math.floor(Date.now() / 1000) - seconds);
  if (gone < 60) return "now";
  if (gone < 3600) return `${Math.floor(gone / 60)}m`;
  if (gone < 86400) return `${Math.floor(gone / 3600)}h`;
  if (gone < 604800) return `${Math.floor(gone / 86400)}d`;
  return `${Math.floor(gone / 604800)}w`;
}

function timeLabel(seconds) {
  const date = new Date(seconds * 1000);
  const day = (d) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const days = Math.round((day(new Date()) - day(date)) / 86400000);
  const clock = date.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  if (days === 0) return `Today ${clock}`;
  if (days === 1) return `Yesterday ${clock}`;
  if (days === -1) return `Tomorrow ${clock}`;
  const sameYear = date.getFullYear() === new Date().getFullYear();
  return `${date.toLocaleDateString([], { weekday: "short", month: "short", day: "numeric", ...(sameYear ? {} : { year: "numeric" }) })} ${clock}`;
}

// A reply that ends with a question shows the question as the title of its choice card, not twice.
function splitQuestion(answer) {
  const text = answer.trim();
  if (!text.endsWith("?")) return { body: text, question: "" };
  const match = text.match(/^([\s\S]*?[.!?\n])?\s*([^.!?\n]*\?)$/);
  if (!match) return { body: "", question: text };
  return { body: (match[1] ?? "").trim(), question: match[2].trim() };
}

function choiceCard(assistant, exchange, active) {
  const { question } = splitQuestion(exchange.answer);
  const option = (key, label, action, extra = "") => {
    const button = element("button", { type: "button", className: `answer ${extra}`, disabled: !active },
      element("span", { className: "key" }, key), element("span", {}, label));
    button.dataset.key = key;
    button.addEventListener("click", action);
    return button;
  };
  return element("div", { className: "ask-card", role: "group", ariaLabel: question || "Choices" },
    element("p", { className: "ask-title" }, question || "Choose an answer"),
    ...exchange.choices.map((choice, index) => option(CHOICE_KEYS[index], choice, () => send(assistant, choice))),
    option(String.fromCharCode(65 + exchange.choices.length), "Something else", () => promptBox().focus(), "other"));
}

const ICONS = {
  copy: "M8 8h10a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-8a2 2 0 0 1-2-2zM16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2",
  check: "M5 12.5 10 17 19 7",
  close: "m6 6 12 12M18 6 6 18",
  speak: "M4 10v4h3l5 4V6L7 10zM16 9a4 4 0 0 1 0 6M18.5 6.5a7.5 7.5 0 0 1 0 11",
  tool: "m5 7 5 5-5 5M13 17h6",
  alert: "M12 4 3 20h18zM12 10v4M12 17v.1",
  clock: "M12 7.5V12l3 2M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16",
  again: "M4 12a8 8 0 0 1 13.7-5.7L20 8.5M20 4v4.5h-4.5M20 12a8 8 0 0 1-13.7 5.7L4 15.5M4 20v-4.5h4.5",
};

function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  path.setAttribute("d", ICONS[name]);
  svg.append(path);
  return svg;
}

// Copy shows a check for a moment, as in Claude and ChatGPT.
// Returns true only when the text is on the clipboard, so "Copied" never shows after a failure.
async function copyText(text, button) {
  try {
    await invoke("copy_text", { text });
    if (button) {
      button.classList.add("done");
      setTimeout(() => button.classList.remove("done"), 1200);
    }
    return true;
  } catch (error) {
    toast(String(error));
    return false;
  }
}

const MARKDOWN_ACTIONS = {
  open: (url) => invoke("open_url", { url }).catch((error) => toast(String(error))),
  copy: (text, button) => copyText(text, button).then((copied) => {
    if (!copied) return;
    button.textContent = "Copied";
    setTimeout(() => { button.textContent = "Copy"; }, 1200);
  }),
};

function actionButton(name, label, run) {
  const button = element("button", { type: "button", className: "act", title: label, ariaLabel: label }, icon(name));
  if (name === "copy") button.append(icon("check"));
  button.addEventListener("click", () => run(button));
  return button;
}

function waitingNode(assistant, turn) {
  if (turn.status === "queued") return element("p", { className: "queued" }, "Queued");
  const clock = element("span", { className: "elapsed" });
  clock.dataset.since = String(turn.time);
  const text = { waiting: `${assistant.name} waits for your approval`, paused: `Paused. ${assistant.name} answers you first, then continues.` }[turn.status] ?? `${assistant.name} is working`;
  const node = element("div", { className: "reply waiting" },
    element("span", { className: "dots", ariaHidden: "true" }, element("i"), element("i"), element("i")),
    text, clock);
  // A turn with a sign of life is not slow. Many tasks take minutes.
  if (turn.status === "working" && !turn.calls?.length) node.append(element("span", { className: "slow" }, "No reply yet. You can stop it and try again."));
  tickClock(clock);
  return node;
}

// After this long with no sign of life, the waiting line says what to do.
const SLOW_REPLY_S = 60;

function tickClock(clock) {
  const gone = Math.max(0, Math.floor(Date.now() / 1000) - Number(clock.dataset.since));
  if (gone >= SLOW_REPLY_S) clock.parentElement?.classList.add("is-slow");
  clock.textContent = gone < 3600 ? `${Math.floor(gone / 60)}:${String(gone % 60).padStart(2, "0")}` : duration(gone);
}

function tickExpiry(node) {
  const left = Number(node.dataset.until) - Math.floor(Date.now() / 1000);
  node.textContent = left > 0 ? `Expires in ${duration(left)}` : "Expired";
}

setInterval(() => {
  document.querySelectorAll(".elapsed").forEach(tickClock);
  document.querySelectorAll(".expires").forEach(tickExpiry);
}, 1000);

const CALL_STATUS = { running: "Running", done: "Done", failed: "Failed", refused: "Refused" };
const ALLOWED_BY = { you: "Allowed by you", rule: "Allowed by a rule", sandbox: "Ran in the sandbox", "agent review": "Checked by the agent", Crewdy: "Changes only what Crewdy keeps, so it needs no approval" };
const REFUSED_BY = { you: "Refused by you", rule: "Refused by a rule", "no answer": "Refused, because no answer came in time" };
// A turn with more tools than this shows the last ones, and a button for the rest.
const CALLS_SHOWN = 5;
const openCalls = new Set();
const allCalls = new Set();

const firstLine = (text) => text.trim().split("\n", 1)[0];

function whoText(call) {
  if (!call.who) return "";
  return (call.status === "refused" ? REFUSED_BY : ALLOWED_BY)[call.who] ?? `Decided by ${call.who}`;
}

// Crewdy's own tools get their input as JSON. The chat and the log show it in words.
const OWN_TOOLS = {
  remember: (input) => ["Remember", input.text],
  forget: () => ["Forget a memory"],
  recall: (input) => ["Search memories", input.query],
  create_routine: (input) => ["Make a routine", [input.name, input.schedule && scheduleText(String(input.schedule))].filter(Boolean).join(", ")],
  list_routines: () => ["List routines"],
  pause_routine: (input) => [input.on ? "Resume a routine" : "Pause a routine"],
};

function toolWords({ name, input }) {
  if (!Object.hasOwn(OWN_TOOLS, name)) return { name, text: String(input ?? ""), more: [["Input", String(input ?? "")]] };
  let fields = {};
  try { fields = Object(JSON.parse(input)); } catch { /* The name of the tool still says enough. */ }
  // The model wrote these fields, so each one can have any type.
  const [label, text] = OWN_TOOLS[name](fields);
  const more = [["You said", fields.evidence], ["Instruction", fields.instruction]];
  return { name: label, text: String(text ?? ""), more: more.filter(([, value]) => value).map(([part, value]) => [part, String(value)]) };
}

function callNode(turn, call) {
  const key = `${turn.id}:${call.id}`;
  const status = turn.status === "waiting" && call.status === "running" ? "Waiting" : CALL_STATUS[call.status] ?? call.status;
  const words = toolWords(call);
  const summary = element("summary", { dataset: { key: `call-${call.id}` } },
    icon("tool"), element("span", { className: "call-name" }, words.name),
    element("span", { className: "call-input" }, firstLine(words.text)),
    element("span", { className: `call-status ${call.status}` }, status));
  const block = (label, text) => element("div", { className: "call-part" }, element("p", { className: "call-label" }, label), element("pre", {}, text));
  const who = whoText(call);
  const node = element("details", { className: "call", open: openCalls.has(key) }, summary,
    element("div", { className: "call-body" }, ...words.more.map(([label, text]) => block(label, text)),
      call.output ? block("Output", call.output) : "",
      who ? element("p", { className: "call-who" }, who) : ""));
  // Saved on the click, not on the later toggle event, so a redraw between them keeps the new state.
  summary.addEventListener("click", () => { if (node.open) openCalls.delete(key); else openCalls.add(key); });
  return node;
}

function callList(turn) {
  const all = allCalls.has(turn.id) || turn.calls.length <= CALLS_SHOWN;
  const shownCalls = all ? turn.calls : turn.calls.slice(-CALLS_SHOWN);
  const box = element("div", { className: "calls", role: "group", ariaLabel: "Tools" });
  if (!all) {
    const more = element("button", { type: "button", className: "calls-more" }, `Show ${turn.calls.length - CALLS_SHOWN} more`);
    more.addEventListener("click", () => { allCalls.add(turn.id); redraw(); });
    box.append(more);
  }
  box.append(...shownCalls.map((call) => callNode(turn, call)));
  return box;
}

const SENSITIVE = {
  delete: "This deletes something, so Crewdy asks you each time.",
  message: "This sends a message to other people, so Crewdy asks you each time.",
  money: "This spends or moves money, so Crewdy asks you each time.",
  password: "This uses a password or a key, so Crewdy asks you each time.",
};

async function decide(approval, decision, card) {
  for (const button of card.querySelectorAll("button")) button.disabled = true;
  try {
    await invoke("decide_approval", { id: approval.id, decision });
    if (decision === "always") forgetRules();
  } catch (error) {
    toast(String(error));
    for (const button of card.querySelectorAll("button")) button.disabled = false;
  }
  await refresh();
}

// What "always" covers: the command on the card, or a web site.
function alwaysLabel(approval) {
  if (approval.tool === "Shell") return "Always allow this command";
  if (approval.tool === "WebFetch") return `Always allow ${approval.rule.split(": ").pop()}`;
  return "Always allow this";
}

// The schedule of a routine in words, with the exact fields after it.
function approvalDetail({ tool, detail }) {
  if (!["create_routine", "pause_routine"].includes(tool)) return detail;
  // The first line is the name, which the bot chose.
  return detail.replace(/^(.*\n)When: (.+)$/m, (line, name, schedule) => {
    const words = scheduleText(schedule);
    return words === schedule ? line : `${name}When: ${words} (${schedule})`;
  });
}

function approvalCard(assistant, approval) {
  const expires = element("span", { className: "expires muted" });
  expires.dataset.until = String(approval.expires);
  tickExpiry(expires);
  const card = element("div", { className: "approval", role: "group", ariaLabel: `${assistant.name} asks: ${approval.title}` });
  const button = (decision, label, tone, title = "") => {
    const node = element("button", { type: "button", className: `push ${tone}`, title, dataset: { key: `${approval.id}-${decision}` } }, label);
    node.addEventListener("click", () => decide(approval, decision, card));
    return node;
  };
  card.append(
    element("div", { className: "approval-head" }, icon("alert"), element("p", { className: "approval-title" }, approval.title), expires),
    element("pre", { className: "approval-detail", tabIndex: 0, ariaLabel: "The exact action" }, approvalDetail(approval)),
    ...(approval.sensitive ? [element("p", { className: "approval-why" }, SENSITIVE[approval.sensitive] ?? "Crewdy asks you each time for this.")] : []),
    element("div", { className: "buttons" },
      button("refuse", "Refuse", ""),
      ...(approval.rule ? [button("always", alwaysLabel(approval), "", `Allow ${approval.rule}. You can change it in Rules.`)] : []),
      // A step with a high price gets no button that stands out.
      button("once", "Allow once", approval.sensitive ? "" : "default")));
  return card;
}

// What to do when the agent of a bot is not ready.
function agentFix(assistant) {
  const harness = view.harnesses.find((item) => item.id === assistant.harness);
  return harness && ["missing", "signed_out"].includes(harness.status) ? harness.fix : "";
}

const routineId = (turn) => Number(turn.origin.slice(ROUTINE.length));

function routineLabel(turn) {
  if (!lists.has(listName("list_routines", turn.bot))) loadList("list_routines", turn.bot, { bot: turn.bot });
  const name = listOf("list_routines", turn.bot)?.find((routine) => routine.id === routineId(turn))?.name;
  return name ? `Routine: ${name}` : "Routine";
}

// A routine has this line in the place of a prompt. It opens the routine in the details.
function routineLine(turn) {
  const button = element("button", { type: "button", title: "Show the routines", dataset: { key: `m${turn.id}-routine` } }, icon("clock"), routineLabel(turn));
  button.addEventListener("click", () => { setCollapsed("details", false); chooseTab("Routines", false); });
  return element("p", { className: "routine-line" }, button);
}

function errorNode(assistant, turn) {
  const fix = turn.status === "failed" ? agentFix(assistant) : "";
  return element("div", { className: "turn-error" }, icon("alert"),
    element("div", {}, element("p", {}, turn.error || (turn.status === "interrupted" ? "This turn stopped before the end." : `${assistant.name} could not answer.`)),
      fix && fix !== turn.error ? element("p", { className: "muted" }, fix) : ""));
}

const count = new Intl.NumberFormat();

// The agent, the model, the time, and the tokens of a reply. It shows on hover and on keyboard focus.
function metaText(turn) {
  return [turn.harness, turn.model, clock.format(new Date((turn.answered || turn.time) * 1000)),
    turn.tokens ? `${count.format(turn.tokens.input)} tokens in, ${count.format(turn.tokens.output)} out` : ""].filter(Boolean).join(" · ");
}

function replyNode(assistant, turn, body, final) {
  return element("div", { className: `message them${final ? " latest" : ""}`, dataset: { key: `m${turn.id}-them` } },
    element("div", { className: "reply" }, ...markdown(body, MARKDOWN_ACTIONS)),
    element("div", { className: "acts" },
      actionButton("copy", "Copy", (button) => copyText(turn.answer, button)),
      actionButton("speak", "Read aloud", () => invoke("speak_text", { bot: assistant.id, text: turn.answer }).catch((error) => toast(String(error)))),
      element("span", { className: "meta" }, metaText(turn))));
}

// The parts of one turn, top to bottom: the prompt, the tools, the reply, and what waits for the person.
function turnParts(assistant, turn, { label, final, approvals }) {
  const parts = label ? [element("p", { className: "time" }, label)] : [];
  if (isNote(turn)) return [...parts, element("p", { className: "note-line" }, turn.answer)];
  if (isRoutine(turn)) parts.push(routineLine(turn));
  else if (turn.prompt) {
    parts.push(element("div", { className: "message you", dataset: { key: `m${turn.id}-you` } },
      element("p", { className: "bubble you" }, turn.prompt),
      element("div", { className: "acts" },
        actionButton("copy", "Copy", (button) => copyText(turn.prompt, button)),
        actionButton("again", "Send again", () => send(assistant, turn.prompt)))));
  }
  const open = isOpen(turn);
  if (!open && turn.prompt && turn.answer && turn.answered >= turn.time) {
    parts.push(element("p", { className: "took" }, `Replied in ${duration(turn.answered - turn.time)}`));
  }
  if (turn.calls?.length) parts.push(callList(turn));
  if (open) {
    // showLive fills this from the stream events, with no redraw of the turn.
    if (turn.status !== "queued") parts.push(element("div", { className: "message them live", hidden: true }, element("div", { className: "reply" })));
    parts.push(waitingNode(assistant, turn), ...approvals.map((approval) => approvalCard(assistant, approval)));
    return parts;
  }
  const choices = turn.answer && turn.choices?.length ? turn.choices : null;
  const body = choices ? splitQuestion(turn.answer).body : turn.answer;
  if (body) parts.push(replyNode(assistant, turn, body, final));
  if (turn.error || ["failed", "interrupted"].includes(turn.status)) parts.push(errorNode(assistant, turn));
  // Only the newest card takes a click. Older questions have their answer below them.
  if (choices && final) parts.push(choiceCard(assistant, turn, !sending));
  return parts;
}

// One box for each turn, by its ID. A refresh builds only the turns that changed, so a long chat stays fast and a
// text selection stays in place.
const rows = new Map();

function clearThread(box) {
  rows.clear();
  box.replaceChildren();
  delete box.dataset.empty;
}

function timeLabelFor(turn, before) {
  if (before) {
    const sameDay = new Date(before * 1000).toDateString() === new Date(turn.time * 1000).toDateString();
    if (sameDay && turn.time - before <= TIME_GAP_S) return "";
  }
  return timeLabel(turn.time);
}

// Puts the turns of the open chat on the page. Returns true when something changed.
function patchThread(box, assistant) {
  const turns = historyOf(assistant);
  let changed = false;
  if (!turns.length) {
    const key = JSON.stringify([assistant.id, assistant.name, assistant.mascot, assistant.avatar, Boolean(photoOf(assistant))]);
    if (box.dataset.empty === key) return false;
    clearThread(box);
    box.dataset.empty = key;
    keepFocus(box, () => box.replaceChildren(emptyChat(assistant)));
    return true;
  }
  if (box.dataset.empty) clearThread(box);
  const top = box.querySelector(":scope > .older");
  if (top && log.complete) { top.remove(); changed = true; }
  if (!top && !log.complete) { box.prepend(element("p", { className: "older" }, "Loading older messages…")); changed = true; }

  const last = turns.findLast((turn) => !isNote(turn));
  const today = new Date().toDateString();
  const seen = new Set();
  let before = 0;
  let place = log.complete ? box.firstElementChild : box.querySelector(":scope > .older").nextElementSibling;
  for (const turn of turns) {
    const final = turn === last;
    const approvals = isOpen(turn) ? view.approvals.filter((approval) => approval.exchange === turn.id) : [];
    const context = [before, final, final && sending, today, assistant.name, final && agentFix(assistant), allCalls.has(turn.id), approvals.map((a) => a.id), isRoutine(turn) && routineLabel(turn)].join("|");
    let row = rows.get(turn.id);
    if (!row) rows.set(turn.id, row = { node: element("div", { className: "turn", dataset: { turn: String(turn.id) } }) });
    // An older turn is the same object at each refresh, so most rows end at this test.
    if (row.turn !== turn || row.context !== context) {
      // The text of an open turn comes from the stream, so a new draft does not build the turn again.
      const json = JSON.stringify(isOpen(turn) ? { ...turn, answer: "" } : turn);
      if (row.json !== json || row.context !== context) {
        const parts = turnParts(assistant, turn, { label: timeLabelFor(turn, before), final, approvals });
        keepFocus(row.node, () => row.node.replaceChildren(...parts));
        row.node.classList.remove("settled");
        changed = true;
      }
      Object.assign(row, { turn, json, context });
    }
    if (row.node === place) place = place.nextElementSibling;
    else { box.insertBefore(row.node, place); changed = true; }
    if (isOpen(turn)) showLive(row);
    seen.add(turn.id);
    before = turn.time;
  }
  if (rows.size > seen.size) {
    for (const [id, row] of rows) if (!seen.has(id)) { row.node.remove(); rows.delete(id); }
    changed = true;
  }
  if (patchProposals(box, assistant, last)) changed = true;
  if (changed) settleTurns();
  return changed;
}

const MEMORIES_OK = "Sounds right";

// What the bot wants to remember from this chat, below the last turn.
function patchProposals(box, assistant, last) {
  // One question of the interview covers all of its memories.
  const asked = last && !isOpen(last) && last.choices?.includes(MEMORIES_OK);
  const open = asked ? [] : view.proposals.filter((memory) => memory.source === assistant.id);
  const old = box.querySelector(":scope > .proposals");
  const signature = JSON.stringify(open);
  if ((old?.dataset.signature ?? "[]") === signature) return false;
  if (!open.length) { old.remove(); return true; }
  const node = old ?? element("div", { className: "proposals", role: "group", ariaLabel: `What ${assistant.name} wants to remember` });
  node.dataset.signature = signature;
  const next = () => (box.querySelector(".proposals .default") ?? promptBox()).focus();
  keepFocus(node, () => node.replaceChildren(element("p", { className: "section" }, `Can ${assistant.name} remember this?`), ...open.map((memory) => proposalCard(memory, next))));
  if (!old) box.append(node);
  return true;
}

// WebKit lays out the whole chat again for each new line of a reply, which takes 300 ms in a chat of 5,000 messages.
// So a finished turn gets its measured height, and leaves the layout while it is off screen.
function settleTurns() {
  const loose = [...rows.values()].filter((row) => !isOpen(row.turn) && !row.node.classList.contains("settled"));
  if (!loose.length) return;
  // The height for contain-intrinsic-size has no padding in it.
  const padding = parseFloat(getComputedStyle(loose[0].node).paddingBottom);
  const heights = loose.map((row) => row.node.getBoundingClientRect().height - padding);
  loose.forEach((row, index) => {
    row.node.style.containIntrinsicBlockSize = `auto ${heights[index]}px`;
    row.node.classList.add("settled");
  });
}

// The text of each open turn from the stream events, by turn ID. It is newer than the text in the view.
const live = new Map();
let liveFrame = 0;

function showStream({ chat, id, text }) {
  live.set(id, text);
  if (chat !== view?.page || liveFrame) return;
  liveFrame = requestAnimationFrame(() => {
    liveFrame = 0;
    for (const row of rows.values()) if (isOpen(row.turn) && live.has(row.turn.id)) showLive(row);
    const box = document.getElementById("messages");
    if (stickToEnd) box.scrollTop = box.scrollHeight;
  });
}

// Changes only the blocks that differ, so a selection in the text above the last line stays.
function showLive(row) {
  const message = row.node.querySelector(".message.live");
  if (!message) return;
  const newest = live.get(row.turn.id) ?? "";
  const text = newest.length >= row.turn.answer.length ? newest : row.turn.answer;
  if (message.dataset.length === String(text.length)) return;
  message.dataset.length = String(text.length);
  message.hidden = !text;
  const reply = message.firstElementChild;
  const blocks = markdown(text, MARKDOWN_ACTIONS);
  blocks.forEach((block, index) => {
    const old = reply.children[index];
    if (!old) reply.append(block);
    else if (!old.isEqualNode(block)) old.replaceWith(block);
  });
  while (reply.children.length > blocks.length) reply.lastElementChild.remove();
}

const STARTERS = ["Plan my day", "Draft a message"];

function emptyChat(assistant) {
  // Starters fill the text box and do not send, so the person can change the words first.
  const starters = STARTERS.map((text) => {
    const button = element("button", { type: "button", className: "starter" }, text);
    button.addEventListener("click", () => {
      const box = promptBox();
      box.value = text;
      fitPrompt();
      box.focus();
      renderComposer(assistant, false);
    });
    return button;
  });
  return element("div", { className: "empty" },
    avatar(assistant, "large"),
    element("p", { className: "empty-name" }, assistant.name),
    element("p", {}, `Say "${assistant.name}", then your prompt. Or type it below.`),
    element("div", { className: "starters" }, ...starters));
}

function renderWelcome() {
  const box = document.getElementById("messages");
  const first = !view.bots.length;
  const signature = first ? "welcome" : "choose";
  if (box.dataset.empty === signature) return;
  clearThread(box);
  box.dataset.empty = signature;
  chatBot = null;
  const icon = element("span", { className: "avatar large add-avatar", ariaHidden: "true" });
  icon.innerHTML = PLUS;
  const add = element("button", { type: "button", className: "push default" }, first ? "Add Your First Bot" : "Add a Bot");
  add.addEventListener("click", () => openAddBot());
  const steps = [
    ["Give your bot a name and an agent", "Use a short name that is easy to say."],
    ["Teach the name", "Say the name 5 times, so Crewdy knows it."],
    ["Say the bot name, then your prompt", "Crewdy sends it and reads the reply aloud."],
  ];
  box.replaceChildren(first
    ? element("div", { className: "empty welcome" }, icon,
        element("p", { className: "empty-name" }, "Welcome to Crewdy"),
        element("p", {}, "Talk to your AI bots by name. Each bot runs on Claude Code, Codex, or Antigravity, with the plan that you already have."),
        element("ol", { className: "welcome-steps" }, ...steps.map(([title, text]) =>
          element("li", {}, element("span", { className: "step-title" }, title), element("span", { className: "muted" }, text)))),
        add)
    : element("div", { className: "empty welcome" }, icon,
        element("p", { className: "empty-name" }, "Choose a bot"),
        element("p", {}, "Open a bot in the sidebar, or add a new one."),
        add));
}

// The chat follows new messages only while the person is at the end, as in Claude and ChatGPT. Else a button offers the jump.
let stickToEnd = true;

function atEnd(box) {
  return box.scrollHeight - box.scrollTop - box.clientHeight < 80;
}

// A screen reader hears one line when a turn ends or needs the person, and not each word of a reply.
const heard = { chat: null, id: null, status: "" };
const HEARD_LIMIT = 300;

function announce(assistant) {
  const turn = lastTurn(assistant);
  const same = heard.chat === assistant.id;
  if (same && heard.id === turn?.id && heard.status === turn?.status) return;
  Object.assign(heard, { chat: assistant.id, id: turn?.id, status: turn?.status });
  if (!same || !turn) return;
  const line = {
    done: `${assistant.name} replied: ${turn.answer.slice(0, HEARD_LIMIT)}`,
    waiting: `${assistant.name} waits for your approval`,
    failed: `${assistant.name} could not answer. ${turn.error}`,
    interrupted: `${assistant.name} stopped. ${turn.error}`,
  }[turn.status];
  if (line) document.getElementById("announcer").textContent = line;
}

function renderChat(assistant) {
  document.getElementById("title").replaceChildren(avatar(assistant, "small"), assistant.name);
  const box = document.getElementById("messages");
  const changedBot = chatBot !== assistant.id;
  if (changedBot) {
    clearThread(box);
    stickToEnd = true;
  }
  const keep = box.scrollTop;
  if (patchThread(box, assistant)) box.scrollTop = stickToEnd ? box.scrollHeight : keep;
  document.getElementById("jump").hidden = stickToEnd || atEnd(box);
  document.getElementById("share").disabled = !historyOf(assistant).length;
  renderRetryBar(assistant);
  renderInterviewBar(assistant);
  renderComposer(assistant, changedBot);
  announce(assistant);
  chatBot = assistant.id;
}

// Near the top of the chat, the next older page loads. The messages on screen stay where they are.
const LOAD_OLDER_PX = 400;

function readOlder(chat) {
  log.loading ??= invoke("history_page", { chat, before: log.turns[0].id })
    .then((older) => {
      if (log.chat !== chat) return;
      log.turns = [...older.filter(isShown), ...log.turns];
      log.complete = older.length < PAGE_SIZE;
    })
    .finally(() => { if (log.chat === chat) log.loading = null; });
  return log.loading;
}

async function loadOlder() {
  const assistant = currentAssistant();
  if (!assistant || log.complete || log.loading || log.chat !== assistant.id) return;
  try { await readOlder(assistant.id); } catch (error) { return toast(String(error)); }
  if (view.page !== assistant.id) return;
  const box = document.getElementById("messages");
  const fromEnd = box.scrollHeight - box.scrollTop;
  patchThread(box, assistant);
  box.scrollTop = box.scrollHeight - fromEnd;
}

// Opens a chat at one message, and loads older pages until the message is there.
async function openMessage(chat, id) {
  await openPage(chat);
  const assistant = currentAssistant();
  if (assistant?.id !== chat) return toast("This chat is not here any more");
  try {
    while (log.chat === chat && !log.complete && log.turns[0].id > id) await readOlder(chat);
  } catch (error) { return toast(String(error)); }
  if (view.page !== chat) return;
  stickToEnd = false;
  patchThread(document.getElementById("messages"), assistant);
  const node = rows.get(id)?.node;
  if (!node) return toast("This message is not here any more");
  node.scrollIntoView({ block: "center" });
  node.classList.add("found");
  setTimeout(() => node.classList.remove("found"), FOUND_MS);
}
const FOUND_MS = 2000;

function isBusy(assistant) {
  return historyOf(assistant).some(isOpen);
}

async function stopTurn(assistant) {
  try { await invoke("stop_turn", { chat: assistant.id }); } catch (error) { toast(String(error)); }
  await refresh();
}

// What a stopped turn did already, so the person knows what Try again can repeat.
function ranText(turn) {
  const ran = (turn.calls ?? []).filter((call) => call.status === "done").map((call) => {
    const { name, text } = toolWords(call);
    return text ? `${name} (${firstLine(text).slice(0, 40)})` : name;
  });
  if (!ran.length) return "No tool ran before it stopped.";
  const more = ran.length > 2 ? ` and ${ran.length - 2} more` : "";
  return `Already done: ${ran.slice(0, 2).join(", ")}${more}.`;
}

function renderRetryBar(assistant) {
  const bar = document.getElementById("retry");
  const turn = lastTurn(assistant);
  const needed = ["failed", "interrupted"].includes(turn?.status);
  const work = !needed || (!isRoutine(turn) && !isInterview(turn)) ? "your last prompt" : isRoutine(turn) ? "its routine" : "its first message";
  const key = needed ? `${turn.id}|${turn.status}|${assistant.name}` : "";
  if (bar.dataset.key === key) return;
  bar.dataset.key = key;
  bar.hidden = !needed;
  if (!needed) return bar.replaceChildren();
  const again = element("button", { type: "button", className: "push" }, "Try again");
  again.addEventListener("click", async () => {
    again.disabled = true;
    stickToEnd = true;
    try { await invoke("retry", { turn: turn.id }); } catch (error) { toast(String(error)); again.disabled = false; }
    await refresh();
  });
  bar.replaceChildren(element("div", { className: "text" },
    element("p", {}, turn.status === "failed" ? `${assistant.name} could not finish ${work}.` : `${assistant.name} stopped before the end.`),
    element("p", { className: "muted" }, ranText(turn))), again);
}

// The interviews that the person skipped after the bot asked, by turn ID. A skip before that stops the turn.
const skipped = new Set(JSON.parse(load("skipped-interviews", "[]")));

// A new bot speaks first. The person can answer, or skip it for good.
function renderInterviewBar(assistant) {
  const bar = document.getElementById("interview");
  const turn = lastTurn(assistant);
  const needed = isInterview(turn) && turn.status !== "failed" && !skipped.has(turn.id);
  const key = needed ? `${turn.id}|${assistant.name}` : "";
  if (bar.dataset.key === key) return;
  bar.dataset.key = key;
  bar.hidden = !needed;
  if (!needed) return bar.replaceChildren();
  const skip = element("button", { type: "button", className: "push" }, "Skip");
  skip.addEventListener("click", async () => {
    skipped.add(turn.id);
    save("skipped-interviews", JSON.stringify([...skipped]));
    renderInterviewBar(assistant);
    promptBox().focus();
    if (isBusy(assistant)) await stopTurn(assistant);
  });
  bar.replaceChildren(element("div", { className: "text" },
    element("p", {}, `${assistant.name} has a few questions first.`),
    element("p", { className: "muted" }, `Answer in the chat, or skip. You can tell ${assistant.name} about you at any time.`)), skip);
}

// The approvals of other bots, in one bar above the chat. A click opens the chat that waited longest.
function renderNeedsBar() {
  tidyNotices();
  const bar = document.getElementById("needs-bar");
  const others = view.approvals.filter((approval) => approval.chat !== view.page).sort((a, b) => a.created - b.created);
  bar.hidden = !others.length;
  if (!others.length) return;
  const names = new Set(others.map((approval) => approval.bot));
  const name = view.bots.find((bot) => bot.id === others[0].bot)?.name ?? "A bot";
  bar.querySelector(".label").textContent = names.size > 1 ? `${names.size} bots wait for your approval` : `${name} waits for your approval: ${others[0].title}`;
  bar.dataset.chat = others[0].chat;
}
document.getElementById("needs-bar").addEventListener("click", (event) => openPage(event.currentTarget.dataset.chat));

// An urgent line goes away when its chat opens, or when the approval that it was about has its answer.
function tidyNotices() {
  for (const node of document.querySelectorAll(".notice.urgent")) {
    const waits = view.approvals.some((approval) => approval.chat === node.dataset.chat);
    if (node.dataset.chat === view.page || (node.dataset.waits && !waits)) node.remove();
    else if (waits) node.dataset.waits = "true";
  }
}

// A line from a bot in another chat. An urgent one stays until the person closes it.
const NOTICE_MS = 8000;
const NOTICES_SHOWN = 3;

function showNotice({ chat, title, text, level }) {
  // The open chat shows the same thing itself.
  if (chat && chat === view?.page && document.hasFocus()) return;
  const list = document.getElementById("notices");
  const node = element("div", { className: `notice ${level}`, dataset: { chat } });
  const open = element("button", { type: "button", className: "notice-text" }, element("span", { className: "notice-title" }, title), element("span", { className: "muted" }, text));
  open.addEventListener("click", () => { node.remove(); if (view.bots.some((bot) => bot.id === chat)) openPage(chat); });
  const close = element("button", { type: "button", className: "close", ariaLabel: "Close" }, icon("close"));
  close.addEventListener("click", () => node.remove());
  node.append(open, close);
  list.append(node);
  while (list.children.length > NOTICES_SHOWN) list.firstElementChild.remove();
  if (level !== "urgent") setTimeout(() => node.remove(), NOTICE_MS);
}

document.getElementById("messages").addEventListener("scroll", (event) => {
  stickToEnd = atEnd(event.target);
  document.getElementById("jump").hidden = stickToEnd;
  if (event.target.scrollTop < LOAD_OLDER_PX) loadOlder();
});
document.getElementById("jump").addEventListener("click", () => {
  const box = document.getElementById("messages");
  box.scrollTo({ top: box.scrollHeight, behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" });
  stickToEnd = true;
});

function promptBox() {
  return document.getElementById("prompt");
}

// The text box grows with the text, up to a limit, then scrolls.
function fitPrompt() {
  const box = promptBox();
  box.style.height = "auto";
  const line = parseFloat(getComputedStyle(box).lineHeight) || 20;
  box.style.height = `${Math.min(box.scrollHeight, line * PROMPT_LINES)}px`;
}

function renderComposer(assistant, changedBot) {
  const box = promptBox();
  if (changedBot) {
    if (chatBot) drafts.set(chatBot, { text: box.value, files: attached.files });
    const draft = drafts.get(assistant.id) ?? { text: "", files: [] };
    box.value = draft.text;
    attached.files = draft.files;
    renderAttachments();
    fitPrompt();
  }
  const hasText = box.value.trim().length > 0 || attached.files.length > 0;
  const voice = document.getElementById("voice");
  // As in Grok: the round button is voice until there is text, then it sends.
  voice.classList.toggle("send", hasText);
  voice.classList.toggle("paused", !hasText && !view.listening);
  voice.disabled = sending;
  voice.ariaPressed = hasText ? null : String(view.listening);
  const label = hasText ? "Send (Return)" : view.listening ? "Crewdy listens for wake names. Click to pause." : "Wake names are paused. Click to listen again.";
  voice.title = label;
  voice.ariaLabel = hasText ? "Send" : "Listening";
  const turn = lastTurn(assistant);
  const asks = !isOpen(turn) && turn?.choices?.length > 0;
  document.getElementById("stop").hidden = !isBusy(assistant);
  document.getElementById("stop").title = `Stop ${assistant.name}`;
  box.placeholder = asks ? "Type your answer, or talk about something else"
    : isBusy(assistant) ? `Add a message. ${assistant.name} reads it next.` : `Ask ${assistant.name} anything`;
  const dictate = document.getElementById("dictate");
  dictate.title = `Talk to ${assistant.name} now, with no wake word`;
  dictate.ariaLabel = dictate.title;
}

async function send(assistant, text) {
  if (sending || !text.trim()) return;
  sending = true;
  stickToEnd = true;
  redraw();
  try {
    await invoke("send_prompt", { bot: assistant.id, text });
    return true;
  } catch (error) {
    toast(String(error));
    return false;
  } finally {
    sending = false;
    await refresh();
    redraw();
  }
}

function currentAssistant() {
  return view?.bots.find((a) => a.id === view.page);
}

async function sendTyped() {
  const assistant = currentAssistant();
  const box = promptBox();
  if (!assistant || (!box.value.trim() && !attached.files.length)) return;
  const typed = box.value;
  const files = attached.files;
  const text = [typed.trim(), ...files.map((file) => `Attached file ${file.name}:\n\`\`\`\n${file.text}\n\`\`\``)].filter(Boolean).join("\n\n");
  box.value = "";
  attached.files = [];
  renderAttachments();
  fitPrompt();
  if (!(await send(assistant, text))) {
    box.value = typed;
    attached.files = files;
    renderAttachments();
    fitPrompt();
    renderComposer(assistant, false);
  }
}

// Attach files: bots take text only, so Crewdy reads text files and puts them in the prompt.
const ATTACH_LIMIT = 100 * 1024;
const attached = { files: [] };

function renderAttachments() {
  const list = document.getElementById("attachments");
  list.hidden = attached.files.length === 0;
  list.replaceChildren(...attached.files.map((file, index) => {
    const remove = element("button", { type: "button", className: "chip-remove", ariaLabel: `Remove ${file.name}`, title: "Remove" }, "×");
    remove.addEventListener("click", () => {
      attached.files.splice(index, 1);
      renderAttachments();
      const assistant = currentAssistant();
      if (assistant) renderComposer(assistant, false);
    });
    return element("span", { className: "chip" }, element("span", { className: "chip-name" }, file.name), remove);
  }));
}

async function attachFiles(list) {
  for (const file of list) {
    if (file.size > ATTACH_LIMIT) { toast(`${file.name} is larger than 100 KB`); continue; }
    const text = await file.text();
    // A NUL byte means a binary file, which a bot cannot read as text.
    if (text.includes("\u0000")) { toast(`${file.name} is not a text file`); continue; }
    attached.files.push({ name: file.name, text });
  }
  renderAttachments();
  const assistant = currentAssistant();
  if (assistant) renderComposer(assistant, false);
  promptBox().focus();
}

const plus = { button: document.getElementById("plus"), menu: document.getElementById("plus-menu") };

function setPlusMenu(open) {
  plus.menu.hidden = !open;
  plus.button.ariaExpanded = String(open);
  if (open) plus.menu.querySelector("button").focus();
}

plus.button.addEventListener("click", () => setPlusMenu(plus.menu.hidden));
plus.menu.addEventListener("keydown", (event) => {
  const items = [...plus.menu.querySelectorAll("button")];
  const index = items.indexOf(document.activeElement);
  if (event.key === "Escape") { setPlusMenu(false); plus.button.focus(); }
  if (event.key === "ArrowDown" || event.key === "ArrowUp") {
    event.preventDefault();
    items[(index + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length].focus();
  }
});
document.addEventListener("pointerdown", (event) => {
  if (!plus.menu.hidden && !event.target.closest("#plus-menu, #plus")) setPlusMenu(false);
});
document.getElementById("attach").addEventListener("click", () => { setPlusMenu(false); document.getElementById("attach-file").click(); });
document.getElementById("attach-file").addEventListener("change", (event) => { attachFiles([...event.target.files]); event.target.value = ""; });
document.getElementById("teach-task").addEventListener("click", async () => {
  setPlusMenu(false);
  const assistant = currentAssistant();
  if (!assistant) return;
  try {
    await invoke("dictate", { bot: assistant.id, task: true });
    toast(`Say the steps of the task. ${assistant.name} learns it.`);
  } catch (error) {
    toast(String(error));
  }
});
document.getElementById("composer").addEventListener("dragover", (event) => event.preventDefault());
document.getElementById("composer").addEventListener("drop", (event) => {
  event.preventDefault();
  if (event.dataTransfer?.files.length) attachFiles([...event.dataTransfer.files]);
});

document.getElementById("stop").addEventListener("click", () => { const a = currentAssistant(); if (a) stopTurn(a); });
document.getElementById("composer").addEventListener("submit", (event) => { event.preventDefault(); sendTyped(); });
promptBox().addEventListener("input", () => { fitPrompt(); const a = currentAssistant(); if (a) renderComposer(a, false); });
promptBox().addEventListener("keydown", (event) => {
  // Return sends and Shift+Return starts a new line. A Return that ends an IME word does not send.
  if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
    event.preventDefault();
    sendTyped();
  }
});
document.getElementById("listen-toggle").addEventListener("click", () => toggleListening().then(refresh));
document.getElementById("voice").addEventListener("click", () => {
  if (promptBox().value.trim() || attached.files.length) sendTyped();
  else toggleListening().then(refresh);
});
document.getElementById("dictate").addEventListener("click", async () => {
  const assistant = currentAssistant();
  if (!assistant) return;
  try { await invoke("dictate", { bot: assistant.id }); toast(`Talk to ${assistant.name} now`); } catch (error) { toast(String(error)); }
});
document.getElementById("share").addEventListener("click", async () => {
  const assistant = currentAssistant();
  if (!assistant) return;
  try { await invoke("copy_chat", { bot: assistant.id }); toast("Chat copied as text"); } catch (error) { toast(String(error)); }
});
// With the focus outside a text field, the letter keys choose on the newest choice card.
document.addEventListener("keydown", (event) => {
  if (event.metaKey || event.ctrlKey || event.altKey || event.target.closest("input, textarea, select, [contenteditable], dialog")) return;
  const key = event.key.length === 1 ? event.key.toUpperCase() : "";
  const choice = key && document.querySelector(`.ask-card .answer[data-key="${key}"]:not(:disabled)`);
  if (!choice) return;
  event.preventDefault();
  choice.click();
});

function row(label, ok, yes, no, hint = "") {
  return element("div", { className: "row" },
    element("span", {}, label),
    element("span", { className: ok ? "ok" : "no", title: ok ? "" : hint }, ok ? yes : no));
}

const PENCIL = '<svg viewBox="0 0 20 20" aria-hidden="true"><path d="m13.5 3.5 3 3L7 16H4v-3z"/></svg>';

function nameLine(assistant) {
  const rename = element("button", { type: "button", className: "icon", title: "Rename", ariaLabel: `Rename ${assistant.name}` });
  rename.innerHTML = PENCIL;
  rename.addEventListener("click", () => startRename(assistant));
  return element("div", { className: "name-line" }, element("h1", {}, assistant.name), rename);
}

// Fun names that are easy to say and to hear: two or three clear syllables, hard consonants,
// no everyday word, and no wake word that another voice assistant already uses.
const WAKE_NAMES = [
  "Ziggy", "Koda", "Pixel", "Rocket", "Mango", "Comet", "Gizmo", "Juno", "Kiwi", "Banjo",
  "Nacho", "Pogo", "Yeti", "Tango", "Domino", "Waffles", "Biscuit", "Pickles", "Moxie", "Zuri",
  "Orbit", "Sparky", "Rufus", "Taco", "Bingo", "Kazoo", "Noodle", "Pumpkin", "Jellybean", "Cosmo",
  "Ramen", "Indigo", "Tofu", "Wombat", "Kipper", "Dynamo", "Zephyr", "Bubba", "Peanut", "Gecko",
  "Mochi", "Turbo", "Fizzy", "Hopper", "Boomer", "Lychee", "Popcorn", "Gumbo",
];

// Picks names that no other bot uses and that start unlike the name of each other bot, so two names never sound alike.
// skip is the ID of the bot that gets the name, or null for a new bot.
function wakeIdeas(skip, count = 4) {
  const others = view.bots.filter((a) => a.id !== skip).map((a) => a.name.toUpperCase());
  const free = WAKE_NAMES.filter((name) => !others.some((word) => word.slice(0, 2) === name.slice(0, 2).toUpperCase()));
  for (let index = free.length - 1; index > 0; index -= 1) {
    const other = Math.floor(Math.random() * (index + 1));
    [free[index], free[other]] = [free[other], free[index]];
  }
  return free.slice(0, count);
}

// Fills box with name idea chips and a button for more. A click on a chip calls pick with the name.
// mousedown keeps the focus in the name field, so a click on a chip does not close a rename first.
function drawIdeas(box, skip, pick) {
  const keepFocus = (button) => { button.addEventListener("mousedown", (event) => event.preventDefault()); return button; };
  const chips = wakeIdeas(skip).map((name) => {
    const chip = keepFocus(element("button", { type: "button", className: "idea" }, name));
    chip.addEventListener("click", () => pick(name));
    return chip;
  });
  const more = keepFocus(element("button", { type: "button", className: "idea more", ariaLabel: "More name ideas", title: "More name ideas" }, "↻"));
  more.addEventListener("click", () => drawIdeas(box, skip, pick));
  box.replaceChildren(element("span", { className: "ideas-label" }, "Try"), ...chips, more);
}

function startRename(assistant) {
  const input = element("input", { className: "rename", value: assistant.name, ariaLabel: "Name", maxLength: 20 });
  const ideas = element("div", { className: "name-ideas", role: "group", ariaLabel: "Name ideas" });
  const box = element("div", { className: "rename-box" }, input, ideas);
  let done = false;
  const finish = (save) => {
    if (done) return;
    done = true;
    const name = input.value.trim();
    box.replaceWith(nameLine(assistant));
    if (save && name && name !== assistant.name) openTeach(assistant, name);
  };
  drawIdeas(ideas, assistant.id, (name) => { input.value = name; finish(true); });
  input.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" && event.key !== "Escape") return;
    // Without this, the same Return key also presses Start in the sheet that opens.
    event.preventDefault();
    finish(event.key === "Enter");
  });
  input.addEventListener("blur", () => finish(false));
  document.querySelector(".name-line").replaceWith(box);
  input.select();
}

function photoButton(assistant) {
  const pencil = element("span", { className: "edit", ariaHidden: "true" });
  pencil.innerHTML = '<svg viewBox="0 0 20 20"><path d="M12.5 4.5l3 3L7 16H4v-3z"/></svg>';
  const button = element("button", { type: "button", className: "photo", ariaLabel: `Edit the avatar of ${assistant.name}` },
    avatar(assistant, "large"), pencil, element("span", { className: "tip", ariaHidden: "true" }, "Edit Avatar"));
  button.addEventListener("click", () => (editor.node.hidden ? openEditor(assistant) : closeEditor()));
  return button;
}

const TABS = ["Profile", "Memories", "Routines", "Activity"];
let detailsTab = TABS.includes(load("details-tab", "")) ? load("details-tab", "") : TABS[0];

function chooseTab(tab, focus) {
  detailsTab = tab;
  save("details-tab", tab);
  redraw();
  if (focus) document.querySelector(`#profile [data-key="tab-${tab}"]`)?.focus();
}

// One tab stop for the bar. The arrows, Home, and End move between tabs, as in macOS and the ARIA tabs pattern.
const TAB_KEYS = { ArrowLeft: -1, ArrowRight: 1, Home: -Infinity, End: Infinity };

function tabBar(label, tabs, current, choose) {
  const bar = element("div", { className: "tabs", role: "tablist", ariaLabel: label });
  bar.append(...tabs.map((tab) => {
    const selected = tab === current;
    const button = element("button", { type: "button", role: "tab", ariaSelected: String(selected), tabIndex: selected ? 0 : -1, dataset: { key: `tab-${tab}` } }, tab);
    button.addEventListener("click", () => choose(tab, false));
    return button;
  }));
  bar.addEventListener("keydown", (event) => {
    const step = TAB_KEYS[event.key];
    if (step === undefined) return;
    event.preventDefault();
    const at = tabs.indexOf(current);
    const next = Number.isFinite(step) ? (at + step + tabs.length) % tabs.length : step < 0 ? 0 : tabs.length - 1;
    choose(tabs[next], true);
  });
  return bar;
}

const STATES = {
  working: ["Working", "Works on a task now"],
  waiting: ["Needs your approval", "Waits for your answer in the chat"],
  interrupted: ["Interrupted", "The last prompt stopped before the end"],
  idle: ["Asleep", "Waits for your next prompt"],
};

// A bot is asleep between prompts.
function statusCard(assistant) {
  // A skipped interview is an interrupted turn for the core, and nothing for the person.
  const skippedOnly = assistant.state === "interrupted" && lastTurn(assistant)?.status !== "interrupted";
  const state = STATES[assistant.state] && !skippedOnly ? assistant.state : "idle";
  const [label, text] = STATES[state];
  const art = element("div", { className: `status-art ${state}`, ariaHidden: "true" }, avatar(assistant));
  if (state === "idle") art.append(element("span", { className: "zz" }, "z"), element("span", { className: "zz small" }, "z"));
  const words = element("span", { className: "text" }, element("p", { className: "label" }, label), element("p", { className: "muted" }, text));
  if (["working", "waiting"].includes(state)) {
    const stop = element("button", { type: "button", className: "push stop-turn" }, "Stop");
    stop.addEventListener("click", () => stopTurn(assistant));
    words.append(stop);
  }
  return element("div", { className: "card status-card" }, words, art);
}

// System voices load once. They read the replies aloud.
let voiceList = null;
const SPEED_CHOICES = [0.8, 1, 1.2, 1.5];

function popup(label, options, chosen, change) {
  const select = element("select", { className: "popup", ariaLabel: label });
  select.append(...options.map(([value, text]) => element("option", { value, selected: value === chosen }, text)));
  select.addEventListener("change", () => change(select.value));
  return select;
}

const AGENT_STATUS = { ready: ["Ready", "ok"], missing: ["Not installed", "no"], signed_out: ["Signed out", "no"], unknown: ["Checking…", "muted"] };

const readyAgents = () => view.harnesses.filter((harness) => harness.status === "ready");

// Asks each agent again whether it is installed and signed in. This can take a few seconds.
let checking = null;

function checkAgents() {
  checking ??= invoke("check_harnesses", {})
    .then((harnesses) => { view.harnesses = harnesses; })
    .catch((error) => toast(String(error)))
    .finally(() => { checking = null; drawAgents(); });
  drawAgents();
  return checking;
}

function drawAgents() {
  if (add.dialog.open) drawAddAgents();
  redraw();
}

// The agents as radio buttons, with the state of each one, and what to do when it is not ready.
function agentList(name, chosen, pick, extra = []) {
  const line = (harness) => {
    const [text, tone] = AGENT_STATUS[harness.status] ?? ["", "muted"];
    const input = element("input", { type: "radio", name, value: harness.id, checked: harness.id === chosen, dataset: { key: `${name}-${harness.id}` } });
    input.addEventListener("change", () => pick(harness.id));
    return element("label", { className: "agent" }, input,
      element("span", { className: "agent-name", title: harness.version ? `Version ${harness.version}` : "" }, harness.name),
      element("span", { className: tone }, text),
      harness.fix && harness.status !== "ready" ? element("span", { className: "agent-fix muted" }, harness.fix) : "");
  };
  const again = element("button", { type: "button", className: "link-button", disabled: Boolean(checking), dataset: { key: `${name}-check` } }, checking ? "Checking…" : "Check again");
  again.addEventListener("click", checkAgents);
  return element("div", { className: "card agents", role: "radiogroup", ariaLabel: "Agent" }, ...[...extra, ...view.harnesses].map(line), again);
}

// An old bot can have an agent that this list does not have. It stays on the list, so the choice is clear.
function harnessCard(assistant) {
  const known = view.harnesses.some((harness) => harness.id === assistant.harness);
  return agentList("agent", assistant.harness,
    (harness) => invoke("set_harness", { bot: assistant.id, harness }).then(refresh).catch((error) => { toast(String(error)); redraw(); }),
    known ? [] : [{ id: assistant.harness, name: assistant.harness_name, status: "", fix: "Choose an agent, so this bot can answer." }]);
}

function voiceCard(assistant) {
  if (!voiceList) {
    voiceList = [];
    invoke("voices").then((list) => { voiceList = list; redraw(); }).catch(() => {});
  }
  const choose = (voice, speed) => invoke("set_voice", { bot: assistant.id, voice, speed })
    .then(refresh).catch((error) => toast(String(error)));
  const voice = popup("Voice", [["", "System voice"], ...voiceList.map((name) => [name, name])], assistant.voice ?? "",
    (value) => choose(value || null, assistant.speed));
  const speed = popup("Speed", SPEED_CHOICES.map((value) => [String(value), `${value.toFixed(1)}x`]), String(assistant.speed),
    (value) => choose(assistant.voice, Number(value)));
  return element("div", { className: "card" },
    element("div", { className: "row" }, element("span", {}, "Voice"), voice),
    element("div", { className: "row" }, element("span", {}, "Speed"), speed),
    // The speech model knows English only.
    element("div", { className: "row" }, element("span", {}, "Language"), element("span", { className: "muted" }, "English")));
}

// A collapsible group. It opens by itself while something in it is not done, until the person opens or closes it.
// The label on the right is "Ready", "Not ready", or a short value when the group has no to-do.
function group(id, title, done, label, ...body) {
  const saved = load(`group-${id}`, "");
  const box = element("details", { className: "group", open: saved ? saved === "open" : !done });
  box.dataset.group = id;
  const summary = element("summary", {},
    element("span", { className: "group-title" }, title),
    element("span", { className: label ? "muted" : done ? "ok" : "no" }, label || (done ? "Ready" : "Not ready")));
  box.append(summary, ...body);
  // Saved on the click, not on the later toggle event, so a redraw between them keeps the new state.
  summary.addEventListener("click", () => save(`group-${id}`, box.open ? "closed" : "open"));
  return box;
}

// The role and the instructions of the open bot. They save when the person leaves a box. The node stays the same
// between redraws, so a redraw never moves the caret or drops typed text.
const PROFILE_STATE = { loading: "Loading…", saved: "Saved", edited: "Not saved yet. It saves when you leave the box.", saving: "Saving…" };

function profileEditor(assistant) {
  const role = element("input", { type: "text", maxLength: 80, disabled: true, placeholder: "For example, Travel planner" });
  const instructions = element("textarea", { rows: 5, disabled: true, placeholder: "How this bot works, what it must do, and what it must not do" });
  const line = element("p", { className: "muted profile-state", role: "status" });
  let saved = null;
  const show = (state, text = PROFILE_STATE[state]) => { line.textContent = text; line.className = `profile-state ${state === "failed" ? "no" : "muted"}`; };
  const fill = (profile) => { saved = profile; };
  const edited = () => role.value !== saved.role || instructions.value !== saved.instructions;
  const store = async () => {
    if (!saved || !edited()) return;
    const next = { role: role.value, instructions: instructions.value };
    show("saving");
    try {
      await invoke("set_bot_profile", { bot: assistant.id, ...next });
      fill(next);
      show(edited() ? "edited" : "saved");
      await refresh();
    } catch (error) {
      show("failed", String(error));
    }
  };
  for (const box of [role, instructions]) {
    box.addEventListener("input", () => show(edited() ? "edited" : "saved"));
    box.addEventListener("blur", store);
  }
  role.addEventListener("keydown", (event) => { if (event.key === "Enter" && !event.isComposing) store(); });
  show("loading");
  invoke("bot_profile", { bot: assistant.id }).then((profile) => {
    fill(profile);
    role.value = profile.role;
    instructions.value = profile.instructions;
    role.disabled = instructions.disabled = false;
    show("saved", "");
  }).catch((error) => show("failed", String(error)));
  return element("div", { className: "profile-editor", dataset: { key: "editor" } },
    element("label", { className: "field" }, element("span", {}, "Role"), role),
    element("label", { className: "field" }, element("span", {}, "Instructions"), instructions), line);
}

// The saved choices from Always allow, by bot. The last list of a bot shows until its new one loads.
const rules = { bot: null, lists: new Map() };
const RULE_LEVELS = [["allow", "Always allow"], ["ask", "Ask first"], ["never", "Never allow"]];

function ruleText(tool) {
  const [kind, rest] = tool.split(/: (.*)/s);
  if (kind === "Shell" && rest) return `Run this command: ${rest}`;
  return kind === "WebFetch" && rest ? `Open pages of ${rest}` : tool;
}

function forgetRules() {
  rules.bot = null;
  settingsSheet.rules = null;
}

async function changeRule(command, args) {
  try { await invoke(command, args); } catch (error) { toast(String(error)); }
  forgetRules();
  redraw();
  if (settingsSheet.dialog.open) loadSection();
}

function ruleRow(rule) {
  const text = ruleText(rule.tool);
  const level = popup(`Rule for ${text}`, RULE_LEVELS, rule.level, (value) => changeRule("set_rule", { bot: rule.bot, tool: rule.tool, level: value }));
  const remove = element("button", { type: "button", className: "chip-remove", ariaLabel: `Remove the rule ${text}`, title: "Remove" }, "×");
  remove.addEventListener("click", () => changeRule("remove_rule", { id: rule.id }));
  return element("div", { className: "rule", dataset: { key: `rule-${rule.id}` } }, element("span", { className: "rule-text", title: text }, text), level, remove);
}

function loadRules(bot) {
  if (rules.bot === bot) return;
  rules.bot = bot;
  invoke("list_rules", { bot }).then((list) => {
    if (JSON.stringify(list) === JSON.stringify(rules.lists.get(bot))) return;
    rules.lists.set(bot, list);
    redraw();
  }).catch(() => {});
}

function rulesGroup(assistant) {
  loadRules(assistant.id);
  const list = rules.lists.get(assistant.id);
  return group("rules", "Rules", true, String(list?.length ?? "…"),
    list?.length ? element("div", { className: "card rules" }, ...list.map(ruleRow))
      : element("p", { className: "muted note" }, `No rules yet. When ${assistant.name} asks and you click Always allow, the rule shows here.`));
}

const headParts = (assistant) => [
  element("div", { className: "who" }, photoButton(assistant), nameLine(assistant)),
  element("p", { className: "section" }, "Status"),
  statusCard(assistant)];

function moreParts(assistant) {
  const teach = element("button", { type: "button", className: "push wide" }, "Teach wake name…");
  teach.addEventListener("click", () => openTeach(assistant, assistant.name));
  const taught = assistant.has_word && !assistant.name_problem;
  return [
    element("p", { className: "section" }, "Agent"),
    harnessCard(assistant),
    rulesGroup(assistant),
    group("voice", "Configure voice", true, `${assistant.voice ?? "System voice"}, ${assistant.speed.toFixed(1)}x`, voiceCard(assistant)),
    group("wake", "Configure wake", taught, "",
      element("div", { className: "card wake" },
        row("Wake name", taught, "Taught", assistant.name_problem ? "Rename the bot" : "Not taught")),
      ...(assistant.name_problem ? [element("p", { className: "muted note" }, assistant.name_problem)] : []),
      teach)];
}

const clock = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });
// The Activity tab shows the newest turns. The chat has them all.
const ACTIVITY_SHOWN = 50;

function activityParts(assistant) {
  const items = historyOf(assistant).filter((turn) => !isNote(turn)).slice(-ACTIVITY_SHOWN).reverse().map((turn) => element("li", { className: "card activity" },
    element("p", { className: "muted time" }, clock.format(new Date(turn.time * 1000))),
    ...(askedText(turn) ? [element("p", { className: "said" }, askedText(turn))] : []),
    element("p", { className: !isOpen(turn) && turn.answer ? "answer" : "answer muted" },
      isOpen(turn) ? `Waiting for ${assistant.name}…` : turn.answer || turn.error)));
  return items.length
    ? [element("ol", { className: "activity-list", ariaLabel: "Activity" }, ...items)]
    : [element("p", { className: "tab-empty" }, `Prompts and replies with ${assistant.name} show up here`)];
}

// The lists of the Memories and Routines tabs, by command and ID. The last list shows until its new one loads.
const lists = new Map();
const listName = (command, id) => `${command}|${id}`;
const listOf = (command, id) => lists.get(listName(command, id))?.list;

async function loadList(command, id, args) {
  const name = listName(command, id);
  const entry = lists.get(name) ?? { asked: 0, json: "", list: null };
  lists.set(name, entry);
  const asked = (entry.asked += 1);
  try {
    const list = await invoke(command, args);
    const json = JSON.stringify(list);
    // An answer to an older question is of no use, and the same answer needs no redraw.
    if (asked !== entry.asked || json === entry.json) return;
    Object.assign(entry, { json, list });
    redraw();
  } catch (error) {
    toast(String(error));
  }
}

// Loads again what the open tab shows. The chat also shows the names of the routines.
async function loadTab() {
  const assistant = view && currentAssistant();
  if (!assistant) return;
  const bot = assistant.id;
  await Promise.all([
    detailsTab === "Memories" && loadList("list_memories", bot, { bot }),
    (detailsTab === "Routines" || lists.has(listName("list_routines", bot))) && loadList("list_routines", bot, { bot }),
    detailsTab === "Routines" && openRuns && loadList("routine_runs", openRuns, { id: openRuns }),
  ]);
}

async function runCommand(command, args) {
  try { await invoke(command, args); } catch (error) { toast(String(error)); return false; }
  await refresh();
  await loadTab();
  return true;
}

const linkButton = (label, run, name = "") => {
  const button = element("button", { type: "button", className: "link-button", ariaLabel: name || null, dataset: { key: label } }, label);
  button.addEventListener("click", run);
  return button;
};

// Memories: what the bots know about the person. A bot's proposal waits for a yes at the top.
const MEMORY_LIMIT = 300;
const editing = { id: 0, text: "" };
const openWhy = new Set();

function dateText(seconds) {
  const date = new Date(seconds * 1000);
  const year = date.getFullYear() === new Date().getFullYear() ? undefined : "numeric";
  return date.toLocaleDateString([], { year, month: "short", day: "numeric" });
}

function memoryForm(assistant) {
  const text = element("input", { type: "text", maxLength: MEMORY_LIMIT, placeholder: "For example, I like window seats", dataset: { key: "memory-new" } });
  let bot = null;
  const scope = popup("Who gets it", [["", "All bots"], [assistant.id, "Only this bot"]], "", (value) => { bot = value || null; });
  const add = element("form", { className: "memory-form" },
    element("label", { className: "field" }, element("span", {}, "Add a memory"), text),
    element("div", { className: "form-line" }, scope, element("button", { type: "submit", className: "push" }, "Add")));
  add.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (text.value.trim() && await runCommand("add_memory", { bot, text: text.value.trim() })) text.value = "";
    text.focus();
  });
  return add;
}

function memoryFrom({ author, source }) {
  const name = view.bots.find((bot) => bot.id === source)?.name ?? "a deleted bot";
  return { you: "Added by you", bot: `Saved by ${name}`, learned: `Learned in your chat with ${name}` }[author];
}

const toNewMemory = () => document.querySelector('[data-key="memory-new"]')?.focus();

async function deleteMemory(memory) {
  const who = memory.bot ? `${nameOf(memory.bot)} forgets` : "All bots forget";
  if (!await confirmSheet("Delete this memory?", `${who} “${memory.text}”. You cannot undo this.`, "Delete")) return;
  if (await runCommand("delete_memory", { id: memory.id })) toNewMemory();
}

function proposalCard(memory, next) {
  const answer = (label, command, tone) => {
    const button = element("button", { type: "button", className: `push ${tone}`, dataset: { key: command } }, label);
    button.addEventListener("click", async () => { if (await runCommand(command, { id: memory.id })) next(); });
    return button;
  };
  return element("div", { className: "card item proposal", role: "group", ariaLabel: `Is this right? ${memory.text}`, dataset: { key: `memory-${memory.id}` } },
    element("p", { className: "item-text" }, memory.text),
    element("p", { className: "muted" }, `For ${memory.bot ? "this bot only" : "all bots"}`),
    memory.evidence ? element("p", { className: "muted said-line" }, `You said: “${memory.evidence}”`) : "",
    element("div", { className: "form-line end" }, answer("No", "delete_memory", ""), answer("Yes", "confirm_memory", "default")));
}

function memoryEditor(memory) {
  const text = element("textarea", { rows: 3, maxLength: MEMORY_LIMIT, value: editing.text, ariaLabel: "Memory", dataset: { key: "memory-edit" } });
  const close = () => { editing.id = 0; redraw(); document.querySelector(`[data-key="memory-${memory.id}"] [data-key="Edit"]`)?.focus(); };
  const store = async () => {
    if (!text.value.trim() || !await runCommand("edit_memory", { id: memory.id, text: text.value.trim() })) return text.focus();
    close();
  };
  text.addEventListener("input", () => { editing.text = text.value; });
  text.addEventListener("keydown", (event) => {
    if (event.isComposing || event.shiftKey || !["Enter", "Escape"].includes(event.key)) return;
    event.preventDefault();
    if (event.key === "Enter") store(); else close();
  });
  return element("div", { className: "card item field", dataset: { key: `memory-${memory.id}` } }, text,
    element("div", { className: "form-line end" }, editorButton("Cancel", close), editorButton("Save", store, true)));
}

function memoryCard(assistant, memory) {
  if (memory.id === editing.id) return memoryEditor(memory);
  const off = memory.off_for.includes(assistant.id);
  const use = element("input", { type: "checkbox", role: "switch", className: "switch", checked: !off, ariaLabel: `${assistant.name} uses this memory`, title: `${assistant.name} uses this memory`, dataset: { key: "use" } });
  use.addEventListener("change", () => runCommand("set_memory_off", { id: memory.id, bot: assistant.id, off: !use.checked }));
  const why = memory.evidence ? element("details", { className: "why", open: openWhy.has(memory.id) },
    element("summary", { dataset: { key: "why" } }, "Why"), element("p", { className: "muted said-line" }, `You said: “${memory.evidence}”`)) : "";
  if (why) why.firstChild.addEventListener("click", () => { if (why.open) openWhy.delete(memory.id); else openWhy.add(memory.id); });
  const edit = () => {
    Object.assign(editing, { id: memory.id, text: memory.text });
    redraw();
    document.querySelector('[data-key="memory-edit"]')?.focus();
  };
  return element("div", { className: `card item${off ? " is-off" : ""}`, dataset: { key: `memory-${memory.id}` } },
    element("div", { className: "item-head" }, element("p", { className: "item-text" }, memory.text), use),
    element("p", { className: "muted" }, [memory.bot ? "Only this bot" : "All bots", memoryFrom(memory), dateText(memory.time)].join(" · ")),
    why,
    element("div", { className: "item-acts" }, linkButton("Edit", edit, `Edit: ${memory.text}`), linkButton("Delete", () => deleteMemory(memory), `Delete: ${memory.text}`)));
}

const memorySignature = (assistant) => JSON.stringify([lists.get(listName("list_memories", assistant.id))?.json, editing.id, view.bots.map((bot) => bot.name)]);

function memoryParts(assistant) {
  const list = listOf("list_memories", assistant.id);
  if (!list) return [element("p", { className: "tab-empty" }, "Loading…")];
  if (!list.length) return [element("p", { className: "tab-empty" }, `${assistant.name} knows nothing about you yet. Add a memory above, or say “remember that…” in the chat.`)];
  const open = list.filter((memory) => !memory.confirmed);
  const known = list.filter((memory) => memory.confirmed);
  return [
    ...(open.length ? [element("p", { className: "section" }, "Is this right?"), ...open.map((memory) => proposalCard(memory, toNewMemory))] : []),
    ...(known.length ? [element("p", { className: "section" }, `What ${assistant.name} can use`), ...known.map((memory) => memoryCard(assistant, memory))] : [])];
}

// A schedule is a cron line. The editor knows the common ones as a plan, and the rest stay a line.
const CRON_DAYS = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
// Weeks start on Monday in the editor, and Sunday is day 0 in cron.
const WEEK = [1, 2, 3, 4, 5, 6, 0];
const dayName = (day, weekday) => new Intl.DateTimeFormat(undefined, { weekday }).format(new Date(2023, 0, 1 + day));

function cronDays(field) {
  const days = new Set();
  for (const part of field.toLowerCase().split(",")) {
    const [from, to = from] = part.split("-").map((name) => (/^[0-7]$/.test(name) ? Number(name) : CRON_DAYS.includes(name) ? CRON_DAYS.indexOf(name) : NaN));
    if (!(from <= to)) return null;
    for (let day = from; day <= to; day += 1) days.add(day % 7);
  }
  return WEEK.filter((day) => days.has(day));
}

function planOf(line) {
  const [minute, hour, date, month, weekday] = line.trim().split(/\s+/);
  const isNumber = (text) => /^\d+$/.test(text);
  const plan = { kind: "custom", time: "08:00", days: [1], date: 1, minute: 0, line };
  if (!isNumber(minute) || month !== "*") return plan;
  if (hour === "*" && date === "*" && weekday === "*") return { ...plan, kind: "hour", minute: Number(minute) };
  if (!isNumber(hour)) return plan;
  plan.time = `${hour.padStart(2, "0")}:${minute.padStart(2, "0")}`;
  if (weekday === "*") return date === "*" ? { ...plan, kind: "day" } : isNumber(date) ? { ...plan, kind: "month", date: Number(date) } : plan;
  const days = date === "*" && cronDays(weekday);
  if (!days) return plan;
  return { ...plan, kind: days.join() === "1,2,3,4,5" ? "weekdays" : "days", days };
}

function lineOf(plan) {
  const [hour, minute] = plan.time.split(":").map(Number);
  return {
    day: `${minute} ${hour} * * *`,
    weekdays: `${minute} ${hour} * * mon-fri`,
    days: `${minute} ${hour} * * ${plan.days.map((day) => CRON_DAYS[day]).join(",")}`,
    hour: `${plan.minute} * * * *`,
    month: `${minute} ${hour} ${plan.date} * *`,
    custom: plan.line.trim(),
  }[plan.kind];
}

function planText({ kind, time, days, date, minute, line }) {
  const [hours, minutes] = time.split(":").map(Number);
  const at = `at ${clock.format(new Date(2023, 0, 1, hours, minutes))}`;
  if (kind === "day" || (kind === "days" && days.length === 7)) return `Every day ${at}`;
  if (kind === "weekdays") return `Weekdays ${at}`;
  if (kind === "days") return days.join() === "6,0" ? `Weekends ${at}` : days.length === 1 ? `Every ${dayName(days[0], "long")} ${at}` : `${days.map((day) => dayName(day, "short")).join(", ")} ${at}`;
  if (kind === "hour") return minute ? `Every hour, ${minute} min after the hour` : "Every hour";
  if (kind === "month") return `Day ${date} of each month ${at}`;
  const [, everyMinutes, everyHours] = line.trim().match(/^(?:\*\/(\d+) \*|0 \*\/(\d+)) \* \* \*$/) ?? [];
  return everyMinutes ? `Every ${everyMinutes} minutes` : everyHours ? `Every ${everyHours} hours` : `Custom schedule: ${line.trim()}`;
}

const scheduleText = (line) => planText(planOf(line));

// Routines: work that the bot does on a schedule. One routine at a time shows its runs.
let openRuns = 0;
const RUN_STATUS = { queued: "Waits for its turn", working: "Working", waiting: "Needs your approval", paused: "Paused", done: "Done", failed: "Failed", interrupted: "Stopped" };

// A second try can repeat a step, so the person first sees the steps that ran.
async function retryRun(routine, run) {
  let turn;
  try { turn = (await invoke("history_page", { chat: routine.bot, before: run.turn + 1 })).at(-1); } catch (error) { return toast(String(error)); }
  if (turn?.id !== run.turn) return toast("This run is not in the chat any more");
  if (await confirmSheet(`Run “${routine.name}” again?`, ranText(turn), "Try again", "default")) await runCommand("retry", { turn: run.turn });
}

function runItem(routine, run) {
  const bad = ["failed", "interrupted"].includes(run.status);
  const text = run.error || run.result;
  return element("li", { dataset: { key: `run-${run.turn}` } },
    element("div", { className: "item-head" }, element("p", {}, timeLabel(run.time)), element("span", { className: `run-status ${bad ? "no" : "muted"}` }, RUN_STATUS[run.status] ?? run.status)),
    run.note ? element("p", { className: "muted" }, run.note) : "",
    text ? element("p", { className: "clamp" }, text) : "",
    element("div", { className: "item-acts" }, linkButton("Open in chat", () => openMessage(routine.bot, run.turn)), bad ? linkButton("Try again", () => retryRun(routine, run)) : ""));
}

function runList(routine) {
  const runs = listOf("routine_runs", routine.id);
  if (!runs?.length) return element("p", { className: "muted runs-empty" }, runs ? "No runs yet" : "Loading…");
  return element("ol", { className: "runs", ariaLabel: `Runs of ${routine.name}` }, ...runs.map((run) => runItem(routine, run)));
}

function showRuns(id) {
  openRuns = id;
  redraw();
  return loadTab();
}

async function deleteRoutine(routine) {
  if (!await confirmSheet(`Delete “${routine.name}”?`, "Crewdy deletes the routine and its run history. The messages stay in the chat. You cannot undo this.", "Delete")) return;
  if (await runCommand("delete_routine", { id: routine.id })) document.querySelector('[data-key="new-routine"]')?.focus();
}

function routineCard(routine) {
  const on = element("input", { type: "checkbox", role: "switch", className: "switch", checked: routine.on, ariaLabel: `Run ${routine.name}`, title: routine.on ? "Pause this routine" : "Turn this routine on", dataset: { key: "on" } });
  on.addEventListener("change", () => runCommand("save_routine", { routine: { ...routine, on: on.checked } }));
  const shown = openRuns === routine.id;
  const runs = linkButton("Runs", () => showRuns(shown ? 0 : routine.id), `Runs of ${routine.name}`);
  runs.ariaExpanded = String(shown);
  const start = async () => { if (await runCommand("run_routine", { id: routine.id })) await showRuns(routine.id); };
  return element("div", { className: `card item${routine.on ? "" : " is-off"}`, role: "group", ariaLabel: routine.name, dataset: { key: `routine-${routine.id}` } },
    element("div", { className: "item-head" }, element("p", { className: "item-text item-name" }, routine.name), on),
    element("p", {}, scheduleText(routine.schedule)),
    element("p", { className: "muted" }, routine.on ? `Next run: ${timeLabel(routine.next)}` : "Paused"),
    element("p", { className: "muted clamp" }, routine.instruction),
    element("div", { className: "item-acts" }, linkButton("Run now", start, `Run ${routine.name} now`), runs,
      linkButton("Edit", () => openRoutine(routine), `Edit ${routine.name}`), linkButton("Delete", () => deleteRoutine(routine), `Delete ${routine.name}`)),
    shown ? runList(routine) : "");
}

const routineSignature = (assistant) => JSON.stringify([lists.get(listName("list_routines", assistant.id))?.json, openRuns,
  lists.get(listName("routine_runs", openRuns))?.json, new Date().toDateString(), assistant.name]);

function routineParts(assistant) {
  const list = listOf("list_routines", assistant.id);
  const add = element("button", { type: "button", className: "push wide", dataset: { key: "new-routine" } }, "New routine…");
  add.addEventListener("click", () => openRoutine({ id: 0, bot: assistant.id, name: "", instruction: "", schedule: "0 8 * * mon-fri", on: true }));
  if (!list) return [element("p", { className: "tab-empty" }, "Loading…")];
  if (!list.length) return [add, element("p", { className: "tab-empty" }, `No routines yet. A routine is work that ${assistant.name} does on a schedule, such as a plan for your day at 8:00. You can also ask for one in the chat.`)];
  return [add, ...list.map(routineCard), element("p", { className: "muted note" }, "Routines run only while this computer is awake and Crewdy is open.")];
}

// The sheet that makes or changes a routine.
const routineSheet = {
  dialog: document.getElementById("routine"),
  name: document.getElementById("routine-name"),
  instruction: document.getElementById("routine-instruction"),
  when: document.getElementById("routine-when"),
  error: document.getElementById("routine-error"),
  routine: null,
  plan: null,
};
const PLAN_KINDS = [["day", "Every day"], ["weekdays", "Weekdays"], ["days", "Days of the week"], ["hour", "Every hour"], ["month", "Every month"], ["custom", "Custom"]];

function planProblem({ kind, time, days, line }) {
  if (kind === "custom") return line.trim() ? "" : "Type a schedule";
  if (kind === "days" && !days.length) return "Choose one day or more";
  return kind !== "hour" && !time ? "Choose a time" : "";
}

function drawPlan() {
  const { plan } = routineSheet;
  const skips = plan.kind === "month" && plan.date > 28 ? ". Shorter months have no run." : "";
  document.getElementById("routine-text").textContent = planProblem(plan) || `${planText(plan)}${skips}`;
}

// A control of the plan. Each change shows the schedule in words below.
function planInput(key, props, read = (input) => input.value) {
  const input = element("input", { value: String(routineSheet.plan[key]), ...props });
  input.addEventListener("input", () => { routineSheet.plan[key] = read(input); drawPlan(); });
  return input;
}

function drawWhen() {
  const { plan } = routineSheet;
  const kind = popup("How often", PLAN_KINDS, plan.kind, (value) => {
    // The custom line starts as the schedule that the person chose before.
    if (value === "custom") plan.line = lineOf(plan);
    plan.kind = value;
    drawWhen();
    routineSheet.when.querySelector("select").focus();
  });
  const time = () => planInput("time", { type: "time", ariaLabel: "Time", required: true });
  const whole = (max) => (input) => Math.min(max, Math.max(Number(input.min), Math.round(Number(input.value)) || Number(input.min)));
  const days = () => element("div", { className: "days", role: "group", ariaLabel: "Days" }, ...WEEK.map((day) => {
    const input = element("input", { type: "checkbox", checked: plan.days.includes(day), ariaLabel: dayName(day, "long") });
    input.addEventListener("change", () => { plan.days = WEEK.filter((item) => (item === day ? input.checked : plan.days.includes(item))); drawPlan(); });
    return element("label", { className: "day" }, input, element("span", {}, dayName(day, "short")));
  }));
  routineSheet.when.replaceChildren(kind, ...{
    day: () => [time()],
    weekdays: () => [time()],
    days: () => [time(), days()],
    hour: () => [element("span", { className: "muted" }, "at minute"), planInput("minute", { type: "number", min: "0", max: "59", ariaLabel: "Minute" }, whole(59))],
    month: () => [element("span", { className: "muted" }, "on day"), planInput("date", { type: "number", min: "1", max: "31", ariaLabel: "Day of the month" }, whole(31)), time()],
    custom: () => [planInput("line", { type: "text", ariaLabel: "Schedule", autocomplete: "off", spellcheck: false }),
      element("p", { className: "muted" }, "Five fields: minute, hour, day, month, weekday. For example, 0 8 * * mon-fri.")],
  }[plan.kind]());
  drawPlan();
}

function routineError(text) {
  routineSheet.error.textContent = text;
  routineSheet.error.hidden = !text;
}

function openRoutine(routine) {
  Object.assign(routineSheet, { routine, plan: planOf(routine.schedule) });
  document.getElementById("routine-title").textContent = routine.id ? "Edit routine" : `New routine for ${nameOf(routine.bot)}`;
  routineSheet.name.value = routine.name;
  routineSheet.instruction.value = routine.instruction;
  routineError("");
  drawWhen();
  routineSheet.dialog.showModal();
  routineSheet.name.focus();
}

document.getElementById("routine-form").addEventListener("input", () => routineError(""));
document.getElementById("routine-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const { name, instruction, plan, routine } = routineSheet;
  const empty = [name, instruction].find((box) => !box.value.trim());
  const problem = empty === name ? "Type a name" : empty ? "Type what the bot must do" : planProblem(plan);
  if (problem) { empty?.focus(); return routineError(problem); }
  try {
    await invoke("save_routine", { routine: { ...routine, name: name.value.trim(), instruction: instruction.value.trim(), schedule: lineOf(plan) } });
  } catch (error) {
    return routineError(String(error));
  }
  routineSheet.dialog.close();
  await loadTab();
});
document.getElementById("routine-cancel").addEventListener("click", () => routineSheet.dialog.close());

// The panel has regions, so a redraw touches only the parts that can change and never the text that the person edits.
let detailsKey = "";
const DETAIL_REGIONS = {
  Profile: (assistant, region) => [region("head"), profileEditor(assistant), region("more")],
  Memories: (assistant, region) => [memoryForm(assistant), region("list")],
  Routines: (assistant, region) => [region("list")],
  Activity: (assistant, region) => [region("list")],
};

function renderDetails(assistant) {
  const profile = document.getElementById("profile");
  const key = `${detailsTab}|${assistant.id}`;
  if (key !== detailsKey) {
    detailsKey = key;
    const region = (name) => element("div", { className: "region", dataset: { region: name } });
    keepFocus(profile, () => profile.replaceChildren(region("tabs"), ...DETAIL_REGIONS[detailsTab](assistant, region)));
    loadTab();
  }
  const fill = (name, nodes) => {
    const box = profile.querySelector(`[data-region="${name}"]`);
    keepFocus(box, () => box.replaceChildren(...nodes));
  };
  fill("tabs", [tabBar("Details", TABS, detailsTab, chooseTab)]);
  if (detailsTab === "Profile") {
    fill("head", headParts(assistant));
    return fill("more", moreParts(assistant));
  }
  if (detailsTab === "Activity") return fill("list", activityParts(assistant));
  // These lists have boxes that the person edits, so they draw again only when something in them changed.
  const box = profile.querySelector('[data-region="list"]');
  const [parts, signature] = { Memories: [memoryParts, memorySignature], Routines: [routineParts, routineSignature] }[detailsTab];
  const now = signature(assistant);
  if (drawn.get(box) === now) return;
  drawn.set(box, now);
  fill("list", parts(assistant));
}
const drawn = new WeakMap();

// Teach wake name: the shown name is the wake word, so Crewdy hears it 5 times before it is saved.
const sheet = {
  dialog: document.getElementById("teach"),
  assistant: null,
  name: "",
  running: false,
};

function drawTakes(current) {
  document.getElementById("teach-takes").replaceChildren(...Array.from({ length: TAKES }, (_, index) => {
    const take = index + 1;
    const state = take < current ? "done" : take === current ? "now" : "";
    return element("li", { className: state, ariaLabel: `Take ${take}` });
  }));
}

function sheetStatus(text, tone = "") {
  const node = document.getElementById("teach-status");
  node.textContent = text;
  node.className = `status-line ${tone}`;
}

function openTeach(assistant, name) {
  Object.assign(sheet, { assistant, name, running: false });
  const say = `Say “${name}” after each tone, 5 times, in your normal voice.`;
  // The name is also the wake word, so a rename saves only after the 5 takes.
  const [title, text] = name.toLowerCase() === assistant.name.toLowerCase()
    ? [`Teach “${name}”`, `${say} Crewdy then wakes ${name} when it hears the name.`]
    : [`Rename to “${name}”`, `${say} Crewdy uses the new name after the 5 takes. Until then, the name stays “${assistant.name}”.`];
  document.getElementById("teach-title").textContent = title;
  document.getElementById("teach-text").textContent = text;
  drawTakes(0);
  sheetStatus("");
  const start = document.getElementById("teach-start");
  start.textContent = "Start";
  start.disabled = false;
  if (!sheet.dialog.open) sheet.dialog.showModal();
  start.focus();
}

async function runTeach() {
  const start = document.getElementById("teach-start");
  if (start.textContent === "Done") return sheet.dialog.close();
  sheet.running = true;
  start.disabled = true;
  drawTakes(1);
  sheetStatus("Get ready");
  try {
    const name = await invoke("teach_wake_name", { bot: sheet.assistant.id, name: sheet.name });
    drawTakes(TAKES + 1);
    sheetStatus(`Crewdy now wakes ${name} when you say “${name}”`, "ok");
    start.textContent = "Done";
    await refresh();
  } catch (error) {
    if (!sheet.dialog.open) return;
    sheetStatus(String(error), "no");
    start.textContent = "Try again";
  } finally {
    sheet.running = false;
    start.disabled = false;
  }
}

listen("training", ({ payload }) => {
  if (!sheet.running) return;
  drawTakes(payload);
  sheetStatus(payload > TAKES ? "Checking the takes…" : `Say “${sheet.name}” now, ${payload} of ${TAKES}`);
});

async function closeTeach() {
  if (sheet.running) await invoke("stop_teaching");
  sheet.dialog.close();
}

// The bot name at the top of the chat opens its details, as the contact name does in Messages.
document.getElementById("title").addEventListener("click", () => setCollapsed("details", false));
document.getElementById("teach-start").addEventListener("click", runTeach);
document.getElementById("teach-cancel").addEventListener("click", closeTeach);
sheet.dialog.addEventListener("cancel", (event) => { event.preventDefault(); closeTeach(); });

// The avatar editor, under the avatar: a color for the mascot, or an uploaded photo, cropped to a 256 px PNG.
const EDITOR_TABS = ["Mascot", "Photo"];
const editor = {
  node: document.getElementById("avatar-editor"),
  assistant: null,
  tab: EDITOR_TABS[0],
  color: "",
  photo: null,
  zoom: 1,
  offset: { x: 0, y: 0 },
};

function canvasOf(size) {
  return Object.assign(document.createElement("canvas"), { width: size, height: size });
}

// The photo fills the circle at zoom 1. Zoom and the drag offset move it inside the circle.
function drawPhoto(context, size) {
  const { bitmap } = editor.photo;
  const cover = Math.max(size / bitmap.width, size / bitmap.height) * editor.zoom;
  const width = bitmap.width * cover;
  const height = bitmap.height * cover;
  const limit = (room) => Math.max(0, room / 2);
  editor.offset.x = Math.min(limit(width - size), Math.max(-limit(width - size), editor.offset.x));
  editor.offset.y = Math.min(limit(height - size), Math.max(-limit(height - size), editor.offset.y));
  const ratio = size / PREVIEW_SIZE;
  context.clearRect(0, 0, size, size);
  context.drawImage(bitmap, (size - width) / 2 + editor.offset.x * ratio, (size - height) / 2 + editor.offset.y * ratio, width, height);
}
const PREVIEW_SIZE = 150;

function photoPng() {
  const canvas = canvasOf(PHOTO_SIZE);
  drawPhoto(canvas.getContext("2d"), PHOTO_SIZE);
  return canvas;
}

function editorButton(label, run, primary = false) {
  const button = element("button", { type: "button", className: primary ? "push default" : "push" }, label);
  button.addEventListener("click", run);
  return button;
}

async function saveAvatar(command, args) {
  try {
    await invoke(command, { bot: editor.assistant.id, ...args });
    closeEditor();
    await refresh();
  } catch (error) {
    toast(`Could not use this image. ${error}`);
  }
}

const colorName = (color) => upperFirst(color.replace("-", " "));

// The mascot of the bot's letter in each color, as radio buttons, so the arrows move between the colors.
function mascotBody() {
  const { letter } = editor.assistant.mascot;
  const store = () => saveAvatar("set_mascot", { color: editor.color });
  const name = element("p", { className: "center" }, colorName(editor.color));
  const colors = view.colors.map(([color, hex]) => {
    const input = element("input", { type: "radio", name: "mascot-color", value: color, checked: color === editor.color, ariaLabel: colorName(color) });
    input.addEventListener("change", () => { editor.color = color; name.textContent = colorName(color); });
    input.addEventListener("keydown", (event) => {
      if (event.key !== "Enter") return;
      // Without this, the same Return key also presses the avatar, which gets the focus next.
      event.preventDefault();
      store();
    });
    const face = element("span", { className: "avatar" }, mascotImage(letter, color));
    face.style.setProperty("--tint", hex);
    return element("label", { className: "color", title: colorName(color) }, input, face);
  });
  return [element("div", { className: "colors", role: "radiogroup", ariaLabel: "Color" }, ...colors), name,
    ...(editor.assistant.avatar ? [element("p", { className: "muted center" }, "The mascot replaces the photo.")] : []),
    element("div", { className: "editor-buttons" }, editorButton("Cancel", closeEditor), editorButton("Set Avatar", store, true))];
}

function uploadBody() {
  if (!editor.photo) {
    return [element("div", { className: "drop" }, element("p", { className: "muted" }, "PNG, JPEG, GIF, or WebP"),
      editorButton("Choose Image…", chooseFile, true))];
  }
  const preview = canvasOf(PREVIEW_SIZE * 2);
  preview.className = "crop";
  drawPhoto(preview.getContext("2d"), PREVIEW_SIZE * 2);
  preview.addEventListener("pointerdown", (event) => {
    preview.setPointerCapture(event.pointerId);
    const start = { x: event.clientX - editor.offset.x, y: event.clientY - editor.offset.y };
    const move = (next) => {
      editor.offset = { x: next.clientX - start.x, y: next.clientY - start.y };
      drawPhoto(preview.getContext("2d"), PREVIEW_SIZE * 2);
    };
    preview.addEventListener("pointermove", move);
    preview.addEventListener("pointerup", () => preview.removeEventListener("pointermove", move), { once: true });
  });
  const slider = element("input", { type: "range", min: "1", max: "4", step: "0.01", value: String(editor.zoom), ariaLabel: "Zoom" });
  slider.addEventListener("input", () => { editor.zoom = Number(slider.value); drawPhoto(preview.getContext("2d"), PREVIEW_SIZE * 2); });
  const { name, bitmap } = editor.photo;
  return [preview, element("p", { className: "muted center" }, `${name} · ${bitmap.width}×${bitmap.height}`),
    element("p", { className: "muted center" }, "Drag to reposition"),
    element("div", { className: "zoom" }, element("span", {}, "−"), slider, element("span", {}, "+")),
    element("div", { className: "editor-buttons" },
      editorButton("Restart", () => { Object.assign(editor, { zoom: 1, offset: { x: 0, y: 0 } }); renderEditor(); }),
      editorButton("Set Avatar", () => saveAvatar("set_avatar", { png: photoPng().toDataURL("image/png").split(",")[1] }), true))];
}

function renderEditor() {
  const reset = element("button", { type: "button", className: "reset", disabled: !editor.assistant.avatar }, "Remove Photo");
  reset.addEventListener("click", async () => { await removeAvatar(editor.assistant); closeEditor(); });
  const choose = (tab, focus) => {
    editor.tab = tab;
    renderEditor();
    if (focus) editor.node.querySelector(`[data-key="tab-${tab}"]`).focus();
  };
  keepFocus(editor.node, () => editor.node.replaceChildren(
    element("div", { className: "editor-head" }, element("p", { className: "editor-title" }, "Avatar"), reset),
    element("div", { className: "editor-tabs" }, tabBar("Kind of avatar", EDITOR_TABS, editor.tab, choose)),
    element("div", { className: "editor-body" }, ...(editor.tab === "Mascot" ? mascotBody() : uploadBody()))));
  placeEditor();
}

function openEditor(assistant) {
  Object.assign(editor, { assistant, tab: EDITOR_TABS[0], color: assistant.mascot.color });
  editor.node.hidden = false;
  renderEditor();
  editor.node.querySelector(".editor-body input:checked").focus();
}

function placeEditor() {
  const box = document.querySelector(".photo").getBoundingClientRect();
  const width = editor.node.offsetWidth;
  editor.node.style.left = `${Math.min(window.innerWidth - width - 8, Math.max(8, box.left + box.width / 2 - width / 2))}px`;
  // A short window keeps the whole editor on screen, even if it covers the avatar.
  editor.node.style.top = `${Math.max(8, Math.min(box.bottom + 10, window.innerHeight - editor.node.offsetHeight - 8))}px`;
}

function closeEditor() {
  if (editor.node.contains(document.activeElement)) document.querySelector(".photo")?.focus();
  editor.node.hidden = true;
  editor.photo = null;
}

function chooseFile() {
  const input = document.getElementById("image-file");
  input.value = "";
  input.click();
}

document.getElementById("image-file").addEventListener("change", async (event) => {
  const [file] = event.target.files;
  if (!file) return;
  try {
    editor.photo = { name: file.name, bitmap: await createImageBitmap(file) };
    Object.assign(editor, { zoom: 1, offset: { x: 0, y: 0 } });
    renderEditor();
  } catch {
    toast("Crewdy cannot read this image");
  }
});
document.addEventListener("pointerdown", (event) => {
  if (!editor.node.hidden && !editor.node.contains(event.target) && !event.target.closest(".photo")) closeEditor();
});
editor.node.addEventListener("keydown", (event) => { if (event.key === "Escape") { event.stopPropagation(); closeEditor(); } });

async function removeAvatar(assistant) {
  try { await invoke("remove_avatar", { bot: assistant.id }); await refresh(); } catch (error) { toast(String(error)); }
}

// Right-click a bot in the sidebar for the native macOS menu, as in Finder.
const MENU_ICONS = {
  pin: "M9 4h6l-1 5 3 3v2H7v-2l3-3zM12 14v6",
  unpin: "M9 4h6l-1 5 3 3v2H7v-2l3-3zM12 14v6M4 4l16 16",
  star: "m12 4 2.4 5 5.4.7-4 3.8 1 5.4L12 16.3 7.2 18.9l1-5.4-4-3.8 5.4-.7z",
  unread: "M6 16V11a6 6 0 0 1 9-5.2M18 11v5l1.5 2h-15L6 16M10 20a2 2 0 0 0 4 0",
  read: "M5 12.5 10 17 19 7",
  copy: ICONS.copy,
  name: "M12.5 4.5l3 3L7 16H4v-3z",
  image: "M4 6h16v12H4zM4 15l4-4 4 4 3-3 5 5M15 9.5h.01",
  wake: "M12 4v9M8 9v4a4 4 0 0 0 8 0V9M12 17v3",
  hide: "M3 3l18 18M10.6 6.1A9 9 0 0 1 21 12a13 13 0 0 1-2.2 2.9M6.6 6.6A13 13 0 0 0 3 12s3.5 6 9 6a8 8 0 0 0 4.2-1.2M9.9 9.9a3 3 0 0 0 4.2 4.2",
  show: "M3 12s3.5-6 9-6 9 6 9 6-3.5 6-9 6-9-6-9-6zM12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6z",
  swap: "M7 7h13l-3-3M17 17H4l3 3",
  export: "M12 4v11m0 0-4-4m4 4 4-4M5 19h14",
  trash: "M5 7h14M10 7V5h4v2M7 7l1 12h8l1-12",
};

function menuIcon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  path.setAttribute("d", MENU_ICONS[name]);
  svg.append(path);
  return svg;
}

const botMenuNode = document.getElementById("bot-menu");

function closeBotMenu() {
  botMenuNode.hidden = true;
}

// A right-click on a bot. Crewdy draws this menu itself, so it can show icons and a red Delete.
function botMenu(event, assistant) {
  event.preventDefault();
  hideHoverCard();
  const call = (command, args) => () => invoke(command, { bot: assistant.id, ...args }).then(refresh).catch((error) => toast(String(error)));
  const onPage = (action) => async () => { await openPage(assistant.id); action(); };
  showMenu(event.clientX, event.clientY, [
    [
      assistant.primary ? null : assistant.pinned
        ? ["unpin", "Unpin", call("set_pinned", { pinned: false })]
        : ["pin", "Pin", call("set_pinned", { pinned: true })],
      assistant.primary ? null : ["star", "Make Primary Bot", call("set_primary")],
      assistant.unread
        ? ["read", "Mark as Read", call("set_unread", { unread: false })]
        : ["unread", "Mark as Unread", call("set_unread", { unread: true })],
    ],
    [["copy", "Copy Bot ID", () => copyText(assistant.id).then((copied) => copied && toast("Bot ID copied"))]],
    [
      ["name", "Rename…", onPage(() => startRename(assistant))],
      ["image", "Set Avatar…", onPage(() => openEditor(assistant))],
      ["wake", "Teach Wake Name…", onPage(() => openTeach(assistant, assistant.name))],
      assistant.avatar ? ["image", "Remove Photo", () => removeAvatar(assistant)] : null,
    ],
    [
      assistant.hidden
        ? ["show", "Show in Sidebar", call("set_hidden", { hidden: false })]
        : ["hide", "Hide from Sidebar", call("set_hidden", { hidden: true })],
      assistant.primary
        ? ["swap", "Replace with Different Bot", () => choosePrimary(assistant)]
        : ["trash", "Delete", () => confirmDelete(assistant), "danger"],
    ],
  ]);
}

// The menu of the open chat, from the three-dot button beside Share.
function chatMenu(button, assistant) {
  const box = button.getBoundingClientRect();
  const empty = !historyOf(assistant).length;
  showMenu(box.right, box.bottom + 6, [
    [["export", "Export Chat", () => exportChat(assistant), "", empty]],
    [["trash", "Delete Chat…", () => confirmDeleteChat(assistant), "danger", empty]],
  ], true);
}

async function exportChat(assistant) {
  try { toast(`Chat saved to ${await invoke("export_chat", { bot: assistant.id })}`, TOAST_PATH_MS); } catch (error) { toast(String(error)); }
}

async function confirmDeleteChat(assistant) {
  const yes = await confirmSheet(`Delete the chat with ${assistant.name}?`,
    `Crewdy deletes every message of this chat from this computer. ${assistant.name} and the activity log stay. You cannot undo this.`, "Delete Chat");
  if (!yes) return;
  try {
    await invoke("delete_chat", { bot: assistant.id });
    toast("Chat deleted");
    await refresh();
  } catch (error) {
    toast(String(error));
  }
}

// Each item is [icon, label, action, class, disabled]. A line separates the groups. x is the left edge, or the right one.
function showMenu(x, y, groups, fromRight = false) {
  const run = (action) => async () => { closeBotMenu(); await action(); };
  const nodes = [];
  for (const group of groups.map((items) => items.filter(Boolean)).filter((items) => items.length)) {
    if (nodes.length) nodes.push(element("hr", { role: "separator" }));
    for (const [iconName, label, action, tone = "", disabled = false] of group) {
      const item = element("button", { type: "button", role: "menuitem", className: tone, disabled }, menuIcon(iconName), label);
      item.addEventListener("click", run(action));
      nodes.push(item);
    }
  }
  botMenuNode.replaceChildren(...nodes);
  botMenuNode.hidden = false;
  const box = botMenuNode.getBoundingClientRect();
  botMenuNode.style.left = `${Math.max(8, Math.min(fromRight ? x - box.width : x, innerWidth - box.width - 8))}px`;
  botMenuNode.style.top = `${Math.max(8, Math.min(y, innerHeight - box.height - 8))}px`;
  botMenuNode.querySelector("button:not(:disabled)")?.focus();
}

botMenuNode.addEventListener("keydown", (event) => {
  const items = [...botMenuNode.querySelectorAll("button:not(:disabled)")];
  const index = items.indexOf(document.activeElement);
  if (event.key === "Escape") { event.stopPropagation(); closeBotMenu(); }
  if (event.key === "ArrowDown" || event.key === "ArrowUp") {
    event.preventDefault();
    items[(index + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length].focus();
  }
});
document.addEventListener("pointerdown", (event) => { if (!botMenuNode.hidden && !event.target.closest("#bot-menu")) closeBotMenu(); });
window.addEventListener("blur", closeBotMenu);

// A sheet that asks once before a step that cannot be undone. It resolves true only for its second button.
function confirmSheet(title, text, ok, tone = "danger") {
  const dialog = document.getElementById("confirm");
  document.getElementById("confirm-title").textContent = title;
  document.getElementById("confirm-text").textContent = text;
  Object.assign(document.getElementById("confirm-ok"), { textContent: ok, className: `push ${tone}` });
  dialog.returnValue = "";
  dialog.showModal();
  return new Promise((resolve) => dialog.addEventListener("close", () => resolve(dialog.returnValue === "ok"), { once: true }));
}

async function confirmDelete(assistant) {
  const yes = await confirmSheet(`Delete ${assistant.name}?`,
    `Crewdy removes ${assistant.name}, its wake name, avatar, chat, routines, and own memories from this computer. You cannot undo this.`, "Delete");
  if (!yes) return;
  try {
    await invoke("delete_bot", { bot: assistant.id });
    toast(`${assistant.name} deleted`);
    await refresh();
  } catch (error) {
    toast(String(error));
  }
}

function choosePrimary(current) {
  openPalette({
    placeholder: "Choose the new primary bot",
    entries: () => view.bots.filter((a) => a.id !== current.id).map((assistant) => ({
      label: assistant.name, hint: assistant.harness_name, lead: avatar(assistant, "small"),
      run: () => invoke("set_primary", { bot: assistant.id }).then(refresh).catch((error) => toast(String(error))) })),
  });
}

async function readView() {
  view = await invoke("view");
  mergeLog();
  for (const turns of Object.values(view.history)) for (const turn of turns) if (!isOpen(turn)) live.delete(turn.id);
  follow(view.page);
  // Draw again only on change, so hover and clicks are not lost every few seconds.
  const json = JSON.stringify(view);
  if (json === shown) return;
  shown = json;
  redraw();
}

// Events can come faster than the view loads. One read runs at a time, and one more waits, so the last read is always
// newer than the last event.
let reading = null;
let readNext = null;

function refresh() {
  if (!reading) return (reading = readView().finally(() => { reading = null; }));
  return (readNext ??= reading.catch(() => {}).then(() => { readNext = null; return refresh(); }));
}

function renderListenPill() {
  const pill = document.getElementById("listen-toggle");
  pill.ariaPressed = String(view.listening);
  pill.querySelector(".label").textContent = view.listening ? "Listening" : "Paused";
  pill.title = view.listening
    ? "Crewdy listens for wake names. Click to pause and turn the microphone off."
    : "Wake names are paused and the microphone is off. Click to listen again.";
  pill.ariaLabel = pill.title;
}

function redraw() {
  renderListenPill();
  if (setupSheet.open) renderSetup();
  const assistant = view.bots.find((a) => a.id === view.page);
  renderSidebar();
  renderNeedsBar();
  // With no bot open, the page shows the welcome, and the details panel has nothing to show.
  document.body.classList.toggle("no-bot", !assistant);
  applyWidth("details");
  if (!assistant) return renderWelcome();
  renderChat(assistant);
  // A rename in progress keeps its text box until the person ends it.
  if (!document.querySelector(".rename-box")) renderDetails(assistant);
}

// The wake word can change the page too, so the history follows each page change that refresh sees.
const history = { back: [], forward: [], current: null, moving: false };

function renderHistory() {
  document.getElementById("back").disabled = history.back.length === 0;
  document.getElementById("forward").disabled = history.forward.length === 0;
}

async function showPage(bot) {
  await invoke("open_page", { bot });
  await refresh();
}

async function openPage(bot) {
  if (bot !== history.current) await showPage(bot);
}

async function move(from, to) {
  const bot = from.pop();
  if (!bot) return;
  to.push(history.current);
  history.moving = true;
  try { await showPage(bot); } finally { history.moving = false; }
}

const goBack = () => move(history.back, history.forward);
const goForward = () => move(history.forward, history.back);

function follow(page) {
  if (history.current && page !== history.current && !history.moving) {
    history.back.push(history.current);
    history.forward.length = 0;
  }
  history.current = page;
  renderHistory();
}

function load(key, fallback) {
  // Storage can be missing in some webviews. Panels then open at their start width.
  try { return localStorage.getItem(key) ?? fallback; } catch { return fallback; }
}

function save(key, value) {
  try { localStorage.setItem(key, String(value)); } catch {}
}

function isCollapsed(name) {
  return document.body.classList.contains(PANELS[name].collapsed);
}

function shownWidth(name) {
  const panel = PANELS[name];
  if (!isCollapsed(name)) return panel.width;
  return panel.rail ? parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--rail")) : 0;
}

function applyWidth(name) {
  const panel = PANELS[name];
  const other = shownWidth(name === "sidebar" ? "details" : "sidebar");
  // The chat column keeps room for its bubbles, whatever the window size.
  const room = window.innerWidth - other - CHAT_MIN;
  const max = Math.max(panel.min, Math.min(panel.max, room));
  const width = Math.round(Math.min(max, Math.max(panel.min, panel.width)));
  // Only the columns use the widths, so a drag restyles them and not the whole page.
  document.querySelector(".columns").style.setProperty(panel.variable, `${width}px`);
  // The top bar draws the panel edges too, so each edge runs the full window height.
  const topbar = document.querySelector(".topbar").style;
  if (name === "sidebar") topbar.setProperty("--side", `${isCollapsed("sidebar") ? shownWidth("sidebar") : width}px`);
  else topbar.setProperty("--detail", isCollapsed("details") || document.body.classList.contains("details-auto") || document.body.classList.contains("no-bot") ? "0px" : `${width}px`);
}

// Under this window width the details panel steps aside, so the chat keeps room to read. The saved choice stays.
const DETAILS_AUTO_HIDE = 1000;

function applyWidths() {
  document.body.classList.toggle("details-auto", window.innerWidth < DETAILS_AUTO_HIDE);
  applyWidth("sidebar");
  applyWidth("details");
}

function setCollapsed(name, collapsed) {
  document.body.classList.toggle(PANELS[name].collapsed, collapsed);
  save(`${name}-collapsed`, collapsed);
  applyWidths();
}

function choose(name, width) {
  const panel = PANELS[name];
  panel.width = Math.min(panel.max, Math.max(panel.min, width));
  save(`${name}-width`, panel.width);
  applyWidths();
}

function initPanel(name) {
  const panel = PANELS[name];
  const handle = document.getElementById(`${name}-resizer`);
  panel.width = Number(load(`${name}-width`, panel.start)) || panel.start;
  document.body.classList.toggle(panel.collapsed, load(`${name}-collapsed`, "false") === "true");
  const widthAt = (x) => (panel.edge === "right" ? x : window.innerWidth - x);
  let before = panel.width;
  handle.addEventListener("pointerdown", (event) => {
    event.preventDefault();
    before = panel.width;
    handle.setPointerCapture(event.pointerId);
    document.body.classList.add("resizing");
  });
  handle.addEventListener("pointermove", (event) => {
    if (!handle.hasPointerCapture(event.pointerId)) return;
    const width = widthAt(event.clientX);
    if (width < COLLAPSE_BELOW) {
      // The panel opens again at the width it had before the drag that collapsed it.
      choose(name, before);
      if (!isCollapsed(name)) setCollapsed(name, true);
      // The rail stays under the pointer, so the same drag can open the sidebar again.
      if (panel.rail) return;
      handle.releasePointerCapture(event.pointerId);
      document.body.classList.remove("resizing");
      return;
    }
    if (isCollapsed(name)) setCollapsed(name, false);
    choose(name, width);
  });
  handle.addEventListener("pointerup", (event) => {
    if (handle.hasPointerCapture(event.pointerId)) handle.releasePointerCapture(event.pointerId);
    document.body.classList.remove("resizing");
  });
  handle.addEventListener("dblclick", () => choose(name, panel.start));
  handle.addEventListener("keydown", (event) => {
    const grow = panel.edge === "right" ? 1 : -1;
    const step = { ArrowLeft: -KEY_STEP * grow, ArrowRight: KEY_STEP * grow }[event.key];
    if (step) choose(name, panel.width + step);
  });
}

const MAC = navigator.userAgent.includes("Mac");
if (MAC) document.documentElement.classList.add("mac");
initPanel("sidebar");
initPanel("details");
applyWidths();
window.addEventListener("resize", applyWidths);

function openBot(index) {
  const assistant = sidebarBots()[index];
  if (assistant) openPage(assistant.id);
}

// The same commands come from the macOS menu bar, the keyboard, and the top bar.
const COMMANDS = {
  back: goBack,
  forward: goForward,
  "toggle-sidebar": () => setCollapsed("sidebar", !isCollapsed("sidebar")),
  "toggle-details": () => setCollapsed("details", !isCollapsed("details")),
  setup: openSetup,
  quit: () => invoke("quit_app"),
  "add-bot": () => openAddBot(),
  settings: () => openSettings(),
  help: () => invoke("open_link", { name: "help" }).catch((error) => toast(String(error))),
  feedback: () => invoke("open_link", { name: "feedback" }).catch((error) => toast(String(error))),
  shortcuts: openShortcuts,
  about: openAbout,
  "prev-bot": () => stepBot(-1),
  "next-bot": () => stepBot(1),
  "toggle-listening": toggleListening,
  "zoom-in": () => stepZoom(1),
  "zoom-out": () => stepZoom(-1),
  "zoom-reset": () => setZoom(1),
  fullscreen: toggleFullscreen,
  palette: () => openPalette(),
  "copy-reply": copyLastReply,
};

// The corner menu. Arrow keys move through it, Right opens Support, and Escape or a click outside closes it.
const corner = {
  button: document.getElementById("corner"),
  menu: document.getElementById("corner-menu"),
  support: document.getElementById("support-menu"),
  supportItem: document.getElementById("support-item"),
};
const menuItems = (menu) => [...menu.querySelectorAll("[role=menuitem]")].filter((item) => !item.hidden);

function crewSize(count) {
  if (!count) return "No bots in your crew yet";
  return count === 1 ? "1 bot in your crew" : `${count} bots in your crew`;
}

function closeSupport(focusItem) {
  corner.support.hidden = true;
  corner.supportItem.setAttribute("aria-expanded", "false");
  if (focusItem) corner.supportItem.focus();
}

function openSupport(focusFirst) {
  const box = corner.supportItem.getBoundingClientRect();
  corner.support.hidden = false;
  const width = corner.support.offsetWidth;
  const left = box.right + 4 + width < window.innerWidth ? box.right + 4 : box.left - width - 4;
  corner.support.style.left = `${Math.max(8, left)}px`;
  corner.support.style.top = `${Math.min(box.top - 6, window.innerHeight - corner.support.offsetHeight - 8)}px`;
  corner.supportItem.setAttribute("aria-expanded", "true");
  if (focusFirst) menuItems(corner.support)[0].focus();
}

function closeMenu(focusButton) {
  closeSupport(false);
  corner.menu.hidden = true;
  corner.button.setAttribute("aria-expanded", "false");
  if (focusButton) corner.button.focus();
}

function openMenu() {
  const box = corner.button.getBoundingClientRect();
  corner.menu.style.left = `${Math.max(8, box.left)}px`;
  corner.menu.style.bottom = `${window.innerHeight - box.top + 6}px`;
  corner.menu.hidden = false;
  corner.button.setAttribute("aria-expanded", "true");
  menuItems(corner.menu)[0].focus();
}

corner.button.addEventListener("click", () => (corner.menu.hidden ? openMenu() : closeMenu(false)));
for (const menu of [corner.menu, corner.support]) {
  menu.addEventListener("click", (event) => {
    const item = event.target.closest("[role=menuitem]");
    if (!item) return;
    if (item === corner.supportItem) return corner.support.hidden ? openSupport(true) : closeSupport(true);
    closeMenu(false);
    COMMANDS[item.dataset.command]();
  });
  menu.addEventListener("keydown", (event) => {
    const items = menuItems(menu);
    const index = items.indexOf(document.activeElement);
    const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
    if (step) {
      event.preventDefault();
      items[(index + step + items.length) % items.length].focus();
    } else if (event.key === "ArrowRight" && document.activeElement === corner.supportItem) {
      event.preventDefault();
      openSupport(true);
    } else if (event.key === "ArrowLeft" && menu === corner.support) {
      event.preventDefault();
      closeSupport(true);
    } else if (event.key === "Escape" && menu === corner.support) {
      event.preventDefault();
      closeSupport(true);
    } else if (event.key === "Escape" || event.key === "Tab") {
      event.preventDefault();
      closeMenu(true);
    }
  });
}
// Support opens on hover, as a macOS submenu does. Another item closes it.
corner.menu.addEventListener("pointerover", (event) => {
  const item = event.target.closest("[role=menuitem]");
  if (!item) return;
  if (item === corner.supportItem) { if (corner.support.hidden) openSupport(false); } else closeSupport(false);
});
document.addEventListener("pointerdown", (event) => {
  const inside = [corner.menu, corner.support, corner.button].some((node) => node.contains(event.target));
  if (!corner.menu.hidden && !inside) closeMenu(false);
});
for (const kbd of document.querySelectorAll("kbd[data-mac]")) kbd.textContent = MAC ? kbd.dataset.mac : "";

// Add Bot: a name, which is also the wake word, and an agent. Then Teach wake name opens for the new bot.
const add = {
  dialog: document.getElementById("add-bot"),
  name: document.getElementById("add-name"),
  agents: document.getElementById("add-agents"),
  // The agent that the person picked, or null while Crewdy picks the first ready one.
  picked: null,
  error: document.getElementById("add-error"),
  submit: document.getElementById("add-submit"),
};

function addError(text) {
  add.error.textContent = text;
  add.error.hidden = !text;
  add.name.setAttribute("aria-invalid", String(Boolean(text)));
}

function openAddBot() {
  if (!view || add.dialog.open) return;
  add.name.value = "";
  add.picked = null;
  drawAddAgents();
  checkAgents();
  add.submit.disabled = false;
  addError("");
  const ideas = wakeIdeas(null);
  add.name.placeholder = ideas[0] ? `For example, ${ideas[0]}` : "";
  drawIdeas(document.getElementById("add-ideas"), null, (name) => { add.name.value = name; addError(""); add.name.focus(); });
  add.dialog.showModal();
  add.name.focus();
}

const addAgent = () => add.picked ?? view.harnesses.find((harness) => harness.status === "ready")?.id ?? view.harnesses[0]?.id;

function drawAddAgents() {
  keepFocus(add.agents, () => add.agents.replaceChildren(agentList("add-agent", addAgent(), (id) => { add.picked = id; drawAddAgents(); })));
}

async function submitAddBot() {
  const name = add.name.value.trim();
  if (!name) return addError("Type a name for the bot");
  add.submit.disabled = true;
  try {
    const id = await invoke("add_bot", { name, harness: addAgent() });
    add.dialog.close();
    await openPage(id);
    const assistant = view.bots.find((a) => a.id === id);
    if (!assistant) return;
    openTeach(assistant, assistant.name);
    // The new bot speaks first when the wake name step ends, in any way.
    sheet.dialog.addEventListener("close", () => {
      invoke("start_interview", { bot: id }).then(refresh).catch((error) => toast(String(error)));
    }, { once: true });
  } catch (error) {
    addError(String(error));
    add.name.focus();
  } finally {
    add.submit.disabled = false;
  }
}

document.getElementById("add-form").addEventListener("submit", (event) => { event.preventDefault(); submitAddBot(); });
document.getElementById("add-cancel").addEventListener("click", () => add.dialog.close());
add.name.addEventListener("input", () => addError(""));

// Setup Checklist: what Crewdy needs before a wake name works.
const setupSheet = document.getElementById("setup");

function renderSetup() {
  const taught = view.bots.filter((a) => a.has_word && !a.name_problem).length;
  const words = view.bots.length > 0 && taught === view.bots.length;
  document.getElementById("setup-list").replaceChildren(
    row("Agents", readyAgents().length > 0, `${readyAgents().map((harness) => harness.name).join(", ")} ready`, "None ready", "Install an agent, or sign in to it. Add Bot shows how."),
    row("Speech models", view.models, "Installed", "Not installed", "Run ./scripts/fetch-models.sh, then open Crewdy again."),
    row("Voice print", view.voice, "Ready", "Not made", "Teach a wake name. Crewdy makes the voice print from the takes."),
    row("Wake names", words, "Taught", view.bots.length ? `${taught} of ${view.bots.length} taught` : "No bots yet", "Teach the wake name of each bot."));
}

function openSetup() {
  if (!view) return;
  renderSetup();
  if (!setupSheet.open) setupSheet.showModal();
}

// Settings, in the sections that the Claude, Codex, and Grok desktop apps use and that apply to Crewdy.
const SECTIONS = ["General", "Appearance", "Voice", "Listening", "Rules", "Activity log", "Privacy"];
const settingsSheet = { dialog: document.getElementById("settings"), section: "General", values: null };

function toggle(label, key, hint = "") {
  const input = element("input", { type: "checkbox", className: "switch", checked: settingsSheet.values[key], role: "switch" });
  input.addEventListener("change", () => saveSettings({ [key]: input.checked }));
  return element("label", { className: "setting" },
    element("span", { className: "text" }, element("p", {}, label), hint ? element("p", { className: "muted" }, hint) : ""), input);
}

function setting(label, control, hint = "") {
  return element("div", { className: "setting" },
    element("span", { className: "text" }, element("p", {}, label), hint ? element("p", { className: "muted" }, hint) : ""), control);
}

function action(label, run, tone = "") {
  const button = element("button", { type: "button", className: `push ${tone}` }, label);
  button.addEventListener("click", run);
  return button;
}

function settingsStatus(text, tone = "") {
  const node = document.getElementById("settings-status");
  node.textContent = text;
  node.className = `status-line left ${tone}`;
}

const SECTION_BODY = {
  General: () => [
    toggle("Open Crewdy at login", "launch_at_login", "Crewdy starts and listens when you log in."),
    toggle("Show Crewdy in the menu bar", "menu_bar", "The menu bar icon shows the status, the last prompt, and the last reply."),
  ],
  Appearance: () => {
    const choices = [["system", "System"], ["light", "Light"], ["dark", "Dark"]].map(([value, text]) => {
      const button = element("button", { type: "button", role: "radio", ariaChecked: String(settingsSheet.values.appearance === value) }, text);
      button.addEventListener("click", () => saveSettings({ appearance: value }));
      return button;
    });
    return [setting("Theme", element("div", { className: "segmented", role: "radiogroup", ariaLabel: "Theme" }, ...choices))];
  },
  Voice: () => {
    if (!voiceList) {
      voiceList = [];
      invoke("voices").then((list) => { voiceList = list; renderSettings(); }).catch(() => {});
    }
    const values = settingsSheet.values;
    return [
      setting("Default voice", popup("Default voice", [["", "System voice"], ...voiceList.map((name) => [name, name])], values.voice ?? "",
        (value) => saveSettings({ voice: value || null })), "For bots that have no voice of their own."),
      setting("Default speed", popup("Default speed", SPEED_CHOICES.map((value) => [String(value), `${value.toFixed(1)}x`]), String(values.speed),
        (value) => saveSettings({ speed: Number(value) }))),
      toggle("Read replies aloud", "speak_replies", "Off: replies show in the chat only."),
    ];
  },
  Listening: () => [
    toggle("Listen for wake names", "listening", "Off: Crewdy does not use the microphone."),
    toggle("Play the wake sound", "wake_sound", "A short tone when Crewdy hears a wake name."),
  ],
  Rules: () => rulesSection(),
  "Activity log": () => logSection(),
  Privacy: () => [
    setting("Your words", "", "Crewdy listens on this computer. Only the text of a prompt goes to the agent of your bot, and to the company that runs that agent."),
    toggle("Learn about you", "learn_memories", "Crewdy saves facts from your own messages only, and shows them in Memories. This uses a little of your agent's plan."),
    setting("Keep chats", daysPopup("Keep chats", "history_days", [0, 30, 90, 365]), "Crewdy deletes older messages by itself."),
    setting("Chats", clearButton(), "All messages with all bots. The activity log stays."),
    setting("Privacy policy", action("Open", () => invoke("open_link", { name: "privacy" }))),
  ],
};

const DAY_NAMES = { 0: "Forever" };

function daysPopup(label, key, choices) {
  const now = settingsSheet.values[key];
  const days = choices.includes(now) ? choices : [...choices, now].sort((a, b) => a - b);
  return popup(label, days.map((value) => [String(value), DAY_NAMES[value] ?? `${value} days`]), String(now), (value) => saveSettings({ [key]: Number(value) }));
}

const nameOf = (id) => view.bots.find((bot) => bot.id === id)?.name ?? "Deleted bot";

function rulesSection() {
  const list = settingsSheet.rules;
  if (!list) return [element("p", { className: "setting muted" }, "Loading…")];
  if (!list.length) return [element("p", { className: "setting muted" }, "No rules yet. When a bot asks and you click Always allow, the rule shows here.")];
  const bots = [...new Set(list.map((rule) => rule.bot))];
  return bots.map((bot) => element("div", { className: "rules-of" }, element("p", { className: "rules-name" }, nameOf(bot)),
    ...list.filter((rule) => rule.bot === bot).map(ruleRow)));
}

// The activity log: newest first, one page at a time.
const audit = { bot: "", tool: "", rows: null, more: false, tools: new Set() };
const WHO = { you: "You", rule: "A rule", sandbox: "The sandbox", "agent review": "The agent", "no answer": "No answer" };
const upperFirst = (text) => text.slice(0, 1).toUpperCase() + text.slice(1);
const auditTime = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });

async function loadAudit(more) {
  const { bot, tool } = audit;
  const before = more ? audit.rows.at(-1).id : null;
  try {
    const page = await invoke("audit_page", { bot: bot || null, tool: tool || null, before });
    // The person changed a filter while this page loaded.
    if (bot !== audit.bot || tool !== audit.tool) return;
    for (const line of page) audit.tools.add(line.tool);
    audit.rows = more ? [...audit.rows, ...page] : page;
    audit.more = page.length === PAGE_SIZE;
  } catch (error) {
    settingsStatus(String(error), "no");
  }
  if (settingsSheet.section === "Activity log") renderSettings();
}

function logTable() {
  if (!audit.rows) return element("p", { className: "log-empty muted" }, "Loading…");
  if (!audit.rows.length) return element("p", { className: "log-empty muted" }, audit.bot || audit.tool ? "Nothing matches these filters" : "Each action of your bots shows here");
  const cell = (text, className = "") => element("td", { className, title: text }, text);
  const table = element("table", { className: "log" },
    element("thead", {}, element("tr", {}, ...["Time", "Bot", "Tool", "What", "Result", "Who"].map((name) => element("th", { scope: "col" }, name)))),
    element("tbody", {}, ...audit.rows.map((line) => [line, toolWords({ name: line.tool, input: line.input })]).map(([line, words]) => element("tr", {},
      cell(auditTime.format(new Date(line.time * 1000))), cell(nameOf(line.bot)), cell(words.name), cell(words.text, "what"),
      cell(upperFirst(firstLine(line.result)), line.result.startsWith("failed") || line.result.startsWith("refused") ? "no" : ""), cell(WHO[line.who] ?? line.who)))));
  return element("div", { className: "log-scroll", tabIndex: 0, role: "region", ariaLabel: "Activity log", dataset: { key: "log-scroll" } }, table);
}

function logSection() {
  const filter = (key) => (value) => { audit[key] = value; audit.rows = null; renderSettings(); loadAudit(false); };
  const scroll = document.querySelector(".log-scroll")?.scrollTop ?? 0;
  const table = logTable();
  requestAnimationFrame(() => { table.scrollTop = scroll; });
  const more = action("Load more", () => loadAudit(true));
  more.hidden = !audit.more;
  return [
    element("div", { className: "log-tools" },
      popup("Bot", [["", "All bots"], ...view.bots.map((bot) => [bot.id, bot.name])], audit.bot, filter("bot")),
      popup("Tool", [["", "All tools"], ...[...audit.tools].sort().map((tool) => [tool, toolWords({ name: tool, input: "" }).name])], audit.tool, filter("tool")),
      element("span", { className: "grow" }), more,
      action("Export CSV", async () => {
        try { settingsStatus(`Saved to ${await invoke("export_audit", {})}`, "ok"); } catch (error) { settingsStatus(String(error), "no"); }
      })),
    table,
    setting("Keep the log", daysPopup("Keep the log", "audit_days", [30, 90, 180, 365]), "Crewdy writes this log, not the bots. No row can change."),
  ];
}

// The data that a section reads when it opens.
async function loadSection() {
  if (settingsSheet.section === "Activity log") return loadAudit(false);
  if (settingsSheet.section !== "Rules") return;
  try { settingsSheet.rules = await invoke("list_rules", { bot: null }); } catch (error) { return settingsStatus(String(error), "no"); }
  renderSettings();
}

// You cannot undo a clear, so the first click only asks, as a macOS destructive button does.
function clearButton() {
  const button = action("Clear All Chats", async () => {
    if (!button.classList.contains("confirm")) {
      button.classList.add("confirm");
      button.textContent = "Click Again to Clear";
      settingsStatus("This deletes the chats of all bots. You cannot undo this.", "no");
      return;
    }
    await invoke("clear_history");
    settingsStatus("Chats cleared", "ok");
    await refresh();
    renderSettings();
  });
  return button;
}

function renderSettings() {
  const nav = SECTIONS.map((name) => {
    const tab = element("button", { type: "button", role: "tab", ariaSelected: String(name === settingsSheet.section) }, name);
    tab.addEventListener("click", () => { settingsSheet.section = name; settingsStatus(""); renderSettings(); loadSection(); });
    return tab;
  });
  document.getElementById("settings-nav").replaceChildren(...nav);
  document.getElementById("settings-title").textContent = settingsSheet.section;
  const body = document.getElementById("settings-body");
  keepFocus(body, () => body.replaceChildren(...SECTION_BODY[settingsSheet.section]()));
}

async function saveSettings(change) {
  const next = { ...settingsSheet.values, ...change };
  try {
    await invoke("set_settings", { settings: next });
    settingsSheet.values = next;
    settingsStatus("");
  } catch (error) {
    settingsStatus(String(error), "no");
  }
  renderSettings();
}

async function openSettings(section) {
  settingsSheet.values = await invoke("settings");
  if (section) settingsSheet.section = section;
  settingsStatus("");
  renderSettings();
  loadSection();
  if (!settingsSheet.dialog.open) settingsSheet.dialog.showModal();
}

// Keyboard Shortcuts and About.
// The sheet lists the same KEYS that the keyboard handler uses, so the two never differ.
const SHORTCUT_COLUMNS = [
  [["Essentials", [["Go to a bot or command", ["palette"]], ["Add bot", ["add-bot"]], ["Go to bot", ["go-to"]], ["Settings", ["settings"]], ["Keyboard shortcuts", ["shortcuts"]]]],
   ["Chat", [["Send prompt", ["send"]], ["New line", ["new-line"]], ["Last prompt again", ["recall"], "In an empty text box"], ["Copy last reply", ["copy-reply"]]]],
   ["Voice", [["Pause or resume listening", ["toggle-listening"]], ["Cancel a prompt", [], 'End it with "cancel"']]]],
  [["Navigation", [["Previous / next bot", ["prev-bot", "next-bot"]], ["Back / forward", ["back", "forward"]], ["Switch bots", ["switch-bot"], `Add ${MAC ? "⇧" : "Shift"} for previous`]]],
   ["Panels", [["Sidebar", ["toggle-sidebar"]], ["Details", ["toggle-details"]]]],
   ["Window", [["Zoom", ["zoom-in", "zoom-out", "zoom-reset"]], ["Full screen", ["fullscreen"]], ...(MAC ? [["Quit Crewdy", ["quit"]]] : [])]]],
];

function keycaps(keys) {
  const parts = MAC ? keys.match(/[⌘⌥⇧⌃]|[^⌘⌥⇧⌃]+/g) : keys.split(/\+(?=.)/);
  return parts.map((part) => element("kbd", {}, part));
}

function shortcutRow([label, commands, hint]) {
  const keys = commands.flatMap((command, index) => [...(index ? [element("span", { className: "slash" }, "/")] : []), ...keycaps(KEYS[command])]);
  return element("li", {},
    element("span", { className: "label" }, label, hint ? element("span", { className: "muted" }, hint) : ""),
    element("span", { className: "keys" }, ...keys));
}

function openShortcuts() {
  document.getElementById("shortcut-list").replaceChildren(...SHORTCUT_COLUMNS.map((column) =>
    element("div", { className: "shortcut-column" }, ...column.flatMap(([title, rows]) =>
      [element("h3", {}, title), element("ul", {}, ...rows.map(shortcutRow))]))));
  const dialog = document.getElementById("shortcuts");
  if (!dialog.open) dialog.showModal();
}

// Zoom steps like Safari, from 50% to 200%. The level stays for the next start.
const ZOOM_STEPS = [0.5, 0.67, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2];
let zoom = 1;
try { zoom = ZOOM_STEPS.includes(Number(localStorage.getItem("zoom"))) ? Number(localStorage.getItem("zoom")) : 1; } catch { zoom = 1; }

function setZoom(level) {
  zoom = level;
  try { localStorage.setItem("zoom", String(level)); } catch { /* The level then lasts until Crewdy quits. */ }
  window.__TAURI__?.webview?.getCurrentWebview().setZoom(level).catch(() => {});
}

function stepZoom(step) {
  const index = ZOOM_STEPS.indexOf(zoom) + step;
  if (index >= 0 && index < ZOOM_STEPS.length) setZoom(ZOOM_STEPS[index]);
}

function stepBot(step) {
  const bots = sidebarBots();
  if (!bots.length) return;
  const index = bots.findIndex((bot) => bot.id === view.page);
  openBot((index + step + bots.length) % bots.length);
}

async function toggleListening() {
  try {
    const settings = await invoke("settings");
    await invoke("set_settings", { settings: { ...settings, listening: !settings.listening } });
    toast(settings.listening ? "Wake names paused. The microphone is off." : "Listening for wake names");
  } catch (error) {
    toast(String(error));
  }
}

async function toggleFullscreen() {
  const current = window.__TAURI__?.window?.getCurrentWindow();
  if (current) await current.setFullscreen(!(await current.isFullscreen()));
}

async function openAbout() {
  try {
    const about = await invoke("about");
    document.getElementById("about-version").textContent = `Version ${about.version}`;
  } catch {
    document.getElementById("about-version").textContent = "";
  }
  document.getElementById("about").showModal();
}
document.querySelector("#about [data-command=help]").addEventListener("click", COMMANDS.help);

// macOS keys follow Safari and Finder. Linux keys follow GNOME.
const KEYS = MAC
  ? { palette: "⌘K", send: "↩", "new-line": "⇧↩", recall: "↑", "copy-reply": "⇧⌘C", back: "⌘[", forward: "⌘]", "toggle-sidebar": "⌃⌘S", "toggle-details": "⌥⌘I", settings: "⌘,", shortcuts: "⌘/",
      "add-bot": "⌘N", "go-to": "⌘1–9", "toggle-listening": "⇧⌘M", "prev-bot": "⌥↑", "next-bot": "⌥↓",
      "switch-bot": "⌃Tab", "zoom-in": "⌘+", "zoom-out": "⌘−", "zoom-reset": "⌘0", fullscreen: "⌃⌘F", quit: "⌘Q" }
  : { palette: "Ctrl+K", send: "Enter", "new-line": "Shift+Enter", recall: "↑", "copy-reply": "Ctrl+Shift+C", back: "Alt+←", forward: "Alt+→", "toggle-sidebar": "F9", "toggle-details": "Ctrl+Alt+I", settings: "Ctrl+,", shortcuts: "Ctrl+/",
      "add-bot": "Ctrl+N", "go-to": "Ctrl+1–9", "toggle-listening": "Ctrl+Shift+M", "prev-bot": "Alt+↑", "next-bot": "Alt+↓",
      "switch-bot": "Ctrl+Tab", "zoom-in": "Ctrl+=", "zoom-out": "Ctrl+−", "zoom-reset": "Ctrl+0", fullscreen: "F11" };

function commandFor(event) {
  const mod = MAC ? event.metaKey : event.ctrlKey;
  if (MAC ? mod && event.key === "[" : event.altKey && event.key === "ArrowLeft") return "back";
  if (MAC ? mod && event.key === "]" : event.altKey && event.key === "ArrowRight") return "forward";
  if (MAC ? mod && event.ctrlKey && event.code === "KeyS" : event.key === "F9") return "toggle-sidebar";
  if (mod && event.altKey && event.code === "KeyI") return "toggle-details";
  if (mod && !event.altKey && event.key === ",") return "settings";
  if (mod && !event.altKey && event.key === "/") return "shortcuts";
  const plain = mod && !event.altKey && !event.shiftKey;
  if (plain && event.code === "KeyN") return "add-bot";
  if (plain && event.code === "KeyK") return "palette";
  if (mod && event.shiftKey && !event.altKey && event.code === "KeyC") return "copy-reply";
  if (mod && event.shiftKey && event.code === "KeyM") return "toggle-listening";
  // In a text field, Option+arrow moves the caret, as in every Mac text box.
  const inText = event.target.closest?.("input, textarea");
  if (event.altKey && !mod && !inText && event.key === "ArrowUp") return "prev-bot";
  if (event.altKey && !mod && !inText && event.key === "ArrowDown") return "next-bot";
  if (event.ctrlKey && event.key === "Tab") return event.shiftKey ? "prev-bot" : "next-bot";
  if (mod && !event.altKey && (event.key === "=" || event.key === "+")) return "zoom-in";
  if (mod && !event.altKey && event.key === "-") return "zoom-out";
  if (plain && event.key === "0") return "zoom-reset";
  // macOS has Enter Full Screen (⌃⌘F) in the View menu already.
  if (!MAC && event.key === "F11") return "fullscreen";
  return null;
}

document.addEventListener("keydown", (event) => {
  const mod = MAC ? event.metaKey : event.ctrlKey;
  const digit = Number(event.key);
  if (mod && !event.altKey && !event.shiftKey && digit >= 1 && digit <= 9) {
    event.preventDefault();
    openBot(digit - 1);
    return;
  }
  const command = commandFor(event);
  if (!command) return;
  event.preventDefault();
  COMMANDS[command]();
});

const LABELS = { back: "Back", forward: "Forward", "toggle-sidebar": "Collapse or expand the sidebar", "toggle-details": "Show or hide the details" };
const BUTTONS = { back: "back", forward: "forward", "toggle-sidebar": "sidebar-toggle", "toggle-details": "details-toggle" };
for (const [command, id] of Object.entries(BUTTONS)) {
  const button = document.getElementById(id);
  button.title = `${LABELS[command]} (${KEYS[command]})`;
  button.addEventListener("click", COMMANDS[command]);
}

// A desktop app shows no browser menu with Reload and Back. Text that people copy keeps it.
document.addEventListener("contextmenu", (event) => {
  const text = event.target.closest(".bubble, .reply, code");
  if (!text && !String(window.getSelection())) event.preventDefault();
});

// The palette: one box to open any bot or run any command, as ⌘K does in Claude, Codex, and T3 Code.
const palette = { dialog: document.getElementById("palette"), input: document.getElementById("palette-input"), list: document.getElementById("palette-list"), items: [], hits: [], active: 0 };
const PALETTE_COMMANDS = [
  ["Add a bot", "add-bot"], ["Settings", "settings"], ["Keyboard shortcuts", "shortcuts"],
  ["Pause or resume listening", "toggle-listening"], ["Copy last reply", "copy-reply"], ["Share this chat", "share"],
  ["Show or hide the sidebar", "toggle-sidebar"], ["Show or hide the details", "toggle-details"], ["Help Center", "help"], ["Send feedback", "feedback"], ["About Crewdy", "about"],
];

// Letters in order, not side by side, so "ks" finds "Keyboard shortcuts". A match at a word start ranks first.
function paletteScore(label, query) {
  if (!query) return 1;
  const text = label.toLowerCase();
  if (text.startsWith(query)) return 4;
  if (text.split(/\s+/).some((word) => word.startsWith(query))) return 3;
  if (text.includes(query)) return 2;
  let at = 0;
  for (const char of query) {
    at = text.indexOf(char, at) + 1;
    if (!at) return 0;
  }
  return 1;
}

function paletteEntries() {
  if (palette.mode) return palette.mode.entries();
  const bots = view.bots.map((assistant) => ({
    group: "Bots", label: assistant.name, hint: assistant.hidden ? "Hidden" : assistant.harness_name, lead: avatar(assistant, "small"), run: () => openPage(assistant.id) }));
  const commands = PALETTE_COMMANDS.map(([label, command]) => ({
    group: "Commands", label, hint: KEYS[command] ?? "", lead: null, run: command === "share" ? () => document.getElementById("share").click() : COMMANDS[command] }));
  return [...bots, ...commands];
}

// Messages of any chat that hold the typed text. They come a moment later, under the bots and commands.
const MESSAGE_SEARCH_MS = 200;
const MESSAGE_SEARCH_MIN = 2;

function searchMessages() {
  clearTimeout(palette.timer);
  const text = palette.input.value.trim();
  palette.hits = [];
  if (palette.mode || text.length < MESSAGE_SEARCH_MIN) return;
  palette.timer = setTimeout(async () => {
    const hits = await invoke("search_history", { text }).catch(() => []);
    // An answer for an older text is of no use.
    if (!palette.dialog.open || palette.input.value.trim() !== text) return;
    palette.hits = hits;
    renderPalette();
  }, MESSAGE_SEARCH_MS);
}

function messageEntry(hit) {
  const assistant = view.bots.find((a) => a.id === hit.bot);
  return { group: "Messages", label: hit.line, hint: `${assistant?.name ?? "Deleted bot"} · ${age(hit.time)}`,
    lead: assistant ? avatar(assistant, "small") : null, run: () => openMessage(hit.chat, hit.id) };
}

function renderPalette() {
  const query = palette.input.value.trim().toLowerCase();
  palette.items = paletteEntries()
    .map((entry, order) => ({ ...entry, score: paletteScore(entry.label, query), order }))
    .filter((entry) => entry.score > 0)
    .sort((a, b) => b.score - a.score || a.order - b.order)
    .concat(palette.hits.map(messageEntry));
  palette.active = Math.min(palette.active, Math.max(0, palette.items.length - 1));
  palette.list.replaceChildren(...(palette.items.length ? palette.items.flatMap((entry, index) => {
    const row = element("li", { id: `palette-${index}`, role: "option", ariaSelected: String(index === palette.active) },
      entry.lead ?? element("span", { className: "lead" }), element("span", { className: "label" }, entry.label),
      entry.hint ? element("span", { className: "hint" }, entry.hint) : "");
    row.addEventListener("mousemove", () => { if (palette.active !== index) { palette.active = index; renderPalette(); } });
    row.addEventListener("click", () => runPalette(index));
    // A search sorts bots and commands by match, so their groups would mix. Messages always come last.
    const head = (!query || entry.group === "Messages") && entry.group && entry.group !== palette.items[index - 1]?.group;
    return head ? [element("li", { className: "palette-group", role: "presentation" }, entry.group), row] : [row];
  }) : [element("li", { className: "palette-empty" }, "No bot, command, or message matches")]));
  palette.input.setAttribute("aria-activedescendant", palette.items.length ? `palette-${palette.active}` : "");
  document.getElementById(`palette-${palette.active}`)?.scrollIntoView({ block: "nearest" });
}

function openPalette(mode = null) {
  if (!view || palette.dialog.open) return;
  palette.mode = mode?.entries ? mode : null;
  palette.input.placeholder = palette.mode?.placeholder ?? "Find a bot, a command, or a message";
  palette.input.value = "";
  palette.active = 0;
  searchMessages();
  renderPalette();
  palette.dialog.showModal();
  palette.input.focus();
}

function runPalette(index) {
  const entry = palette.items[index];
  if (!entry) return;
  palette.dialog.close();
  entry.run();
}

palette.input.addEventListener("input", () => { palette.active = 0; searchMessages(); renderPalette(); });
palette.input.addEventListener("keydown", (event) => {
  const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
  if (step && palette.items.length) {
    event.preventDefault();
    palette.active = (palette.active + step + palette.items.length) % palette.items.length;
    renderPalette();
  } else if (event.key === "Enter") {
    event.preventDefault();
    runPalette(palette.active);
  }
});
palette.dialog.addEventListener("click", (event) => { if (event.target === palette.dialog) palette.dialog.close(); });

function copyLastReply() {
  const assistant = currentAssistant();
  const reply = assistant && historyOf(assistant).findLast((exchange) => exchange.answer)?.answer;
  if (!reply) return toast("No reply to copy");
  copyText(reply).then((copied) => copied && toast("Last reply copied"));
}

// Up in an empty text box brings back the last prompt to this bot, as in a terminal and in Codex.
promptBox().addEventListener("keydown", (event) => {
  const box = promptBox();
  if (event.key !== "ArrowUp" || box.value || event.altKey || event.metaKey || event.ctrlKey || event.shiftKey) return;
  const assistant = currentAssistant();
  const last = assistant && historyOf(assistant).findLast((exchange) => exchange.prompt && !isRoutine(exchange))?.prompt;
  if (!last) return;
  event.preventDefault();
  box.value = last;
  box.setSelectionRange(last.length, last.length);
  fitPrompt();
  renderComposer(assistant, false);
});

document.getElementById("side-search").addEventListener("click", () => openPalette());
document.getElementById("side-add").addEventListener("click", () => openAddBot());

document.getElementById("chat-menu").addEventListener("click", (event) => { const a = currentAssistant(); if (a) chatMenu(event.currentTarget, a); });

listen("stream", ({ payload }) => showStream(payload));
listen("notice", ({ payload }) => showNotice(payload));
listen("menu", (event) => COMMANDS[event.payload]?.());
if (zoom !== 1) setZoom(zoom);
listen("changed", () => { refresh(); loadTab(); });
setInterval(refresh, REFRESH_MS);
refresh();
