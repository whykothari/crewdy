// Commands and events go through the Crewdy server (bridge.js). Tests with mock.js use window.__TAURI__.
const { invoke, listen } = window.crewdyBridge ?? { invoke: window.__TAURI__.core.invoke, listen: window.__TAURI__.event.listen };

const REFRESH_MS = 3000;
const PHOTO_SIZE = 256;
const TAKES = 5;
const TOAST_MS = 2500;
// A line with a file path takes longer to read.
const TOAST_PATH_MS = 7000;
const STATUS = 0;
const IDLE_LINES = ["Say a bot’s name to talk", "Wake names paused"];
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

// The mascot of the bot, or the photo that the person chose. A deleted bot has none.
function avatar(assistant, size = "") {
  if (!assistant.mascot) return element("span", { className: `avatar plain ${size}`, ariaHidden: "true" }, "?");
  const url = photoOf(assistant);
  const { letter, color, hex } = assistant.mascot;
  const node = element("span", { className: `avatar ${size}` }, url ? element("img", { src: url, alt: "" }) : mascotImage(letter, color));
  node.style.setProperty("--tint", hex);
  return node;
}

// A page of the window is a bot or a chat of more bots. A group and a channel have a kind, and a bot has none.
const isChat = (item) => Boolean(item.kind);
const botOf = (id) => view.bots.find((bot) => bot.id === id);
const chatOf = (id) => view.chats.find((chat) => chat.id === id);
const pageOf = (id) => botOf(id) ?? chatOf(id);
const nameOf = (id) => botOf(id)?.name ?? "Deleted bot";

// The bot of a turn. In a group each turn has its own one, and the words of a deleted bot stay in the chat.
function speakerOf(assistant, turn) {
  return isChat(assistant) ? botOf(turn.bot) ?? { id: turn.bot, name: "Deleted bot" } : assistant;
}

// The picture of a bot or a chat: the icon of the chat, or its first two bots.
function face(item, size = "") {
  if (!isChat(item)) return avatar(item, size);
  const bots = item.bots.map(botOf).filter(Boolean).slice(0, 2);
  if (item.icon || item.kind === "channel" || bots.length < 2) {
    const node = element("span", { className: `avatar plain ${size}`, ariaHidden: "true" }, item.icon || "#");
    node.style.setProperty("--tint", tintOf(item.name));
    return node;
  }
  return element("span", { className: `avatar stack ${size}` }, ...bots.map((bot) => avatar(bot)));
}

// The turns of the open chat: the newest ones from the view, and the older ones that the person scrolled to.
const log = { chat: null, turns: [], complete: true, loading: null };

// A turn that the person did not type has another origin.
const ROUTINE = "routine:";
const isRoutine = (turn) => turn.origin.startsWith(ROUTINE);
const isInterview = (turn) => turn?.origin === "interview";
const ASKED = "bot:";
// The bot that gave this turn to another bot, or null.
const askerId = (turn) => (turn.origin.startsWith(ASKED) ? turn.origin.slice(ASKED.length) : null);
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
const ENDED_BADLY = ["failed", "interrupted"];
// A prompt with more than one mention makes one turn for each bot, all in the same moment.
const samePrompt = (one, two) => one.bot !== two.bot && one.origin === "user" && two.origin === "user" && one.prompt === two.prompt && Math.abs(one.time - two.time) <= 1;
const isOpen = (turn) => OPEN_STATES.includes(turn?.status);

function lastTurn(assistant) {
  return historyOf(assistant).findLast((turn) => !isNote(turn));
}

function lastTime(assistant) {
  const turn = lastTurn(assistant);
  return turn ? Math.max(turn.time, turn.answered ?? 0) : 0;
}

const needsText = (item) => (item.state === "waiting" ? "Needs your approval" : "Has a question for you");

// A row shows one line of plain text, so the marks of Markdown go away.
const plainLine = (text) => text.replace(/\*\*|`|^#+ |^[-*] /gm, "");

function preview(assistant) {
  if (assistant.needs) return needsText(assistant);
  const turn = lastTurn(assistant);
  if (!turn) return "No messages yet";
  if (isChat(assistant)) {
    const { name } = speakerOf(assistant, turn);
    return isOpen(turn) ? `${name} is working` : `${name}: ${turn.error || plainLine(turn.answer)}`;
  }
  if (turn.error && !isOpen(turn)) return turn.error;
  const asked = withoutQuotes(askedText(turn));
  const answer = plainLine(turn.answer);
  return (isOpen(turn) ? asked || answer : answer || asked) || "No messages yet";
}

// What started a turn: the words of the person, the names of their files, or the name of the routine.
function askedText(turn) {
  return isRoutine(turn) ? routineLabel(turn) : turn.prompt || turn.attached.map((file) => file.name).join(", ");
}

function toast(text, ms = TOAST_MS) {
  const node = document.getElementById("toast");
  node.textContent = text;
  node.hidden = false;
  // An open sheet covers the chat column, so the toast goes above the sheet. A popover that shows cannot show again.
  node.popover = null;
  if (node.showPopover && document.querySelector("dialog:modal")) {
    node.popover = "manual";
    node.showPopover();
  }
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => { node.hidden = true; }, ms);
}

// The avatar with its marks: a star on the primary bot, a dot on a bot with an unread reply, and the approvals that wait.
function markedAvatar(assistant, size = "") {
  return element("span", { className: "avatar-wrap" }, face(assistant, size),
    assistant.primary ? element("span", { className: "badge star", title: "Primary bot", ariaLabel: "Primary bot" }, "★") : "",
    assistant.needs ? element("span", { className: "badge needs", title: needsText(assistant), ariaLabel: needsText(assistant) }, String(assistant.needs))
      : assistant.unread ? element("span", { className: "badge unread", ariaLabel: "Unread" }) : "");
}

// A span, not a button, because the row is a button. Keyboard users open the same menu with the context menu key.
function moreButton(assistant) {
  const more = element("span", { className: "more", title: "More", ariaHidden: "true" });
  more.innerHTML = '<svg viewBox="0 0 20 20"><circle cx="5" cy="10" r="1.5"/><circle cx="10" cy="10" r="1.5"/><circle cx="15" cy="10" r="1.5"/></svg>';
  more.addEventListener("click", (event) => {
    event.stopPropagation();
    const box = more.getBoundingClientRect();
    rowMenu({ preventDefault() {}, clientX: box.left, clientY: box.bottom + 4 }, assistant);
  });
  return more;
}

function sidebarButton(assistant, kind) {
  const label = `${assistant.name}${assistant.primary ? ", primary bot" : ""}${assistant.needs ? `, ${needsText(assistant).toLowerCase()}` : ""}${assistant.unread ? ", unread" : ""}`;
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
  button.dataset[isChat(assistant) ? "chat" : "bot"] = assistant.id;
  if (assistant.id === view.page && !screen) button.setAttribute("aria-current", "page");
  button.addEventListener("click", () => openPage(assistant.id));
  button.addEventListener("contextmenu", (event) => rowMenu(event, assistant));
  button.addEventListener("mouseenter", () => { hoverTimer = setTimeout(() => showHoverCard(button, assistant), HOVER_DELAY_MS); });
  button.addEventListener("mouseleave", hideHoverCard);
  button.addEventListener("focus", () => showHoverCard(button, assistant));
  button.addEventListener("blur", hideHoverCard);
  return button;
}

const sidebarBots = () => view.bots.filter((bot) => !bot.hidden);
const sidebarChats = () => view.chats.filter((chat) => !chat.archived);
// The order that ⌘1–9 and ⌥↑/⌥↓ follow: what the sidebar shows, top to bottom.
const sidebarItems = () => (view ? [...sidebarBots(), ...sidebarChats()] : []);

// Each refresh builds a region again. These two helpers find the focused control again by a key,
// so a refresh never drops the keyboard focus or the caret.
const FOCUSABLE = "button, input, select, textarea, a[href], [tabindex]";

function focusKey(node) {
  const own = node.dataset.key ?? (node.dataset.bot ? `bot:${node.dataset.bot}` : null) ?? (node.dataset.chat ? `chat:${node.dataset.chat}` : null)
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

// A part of the sidebar that stays closed until a click.
function foldedRows(id, title, items) {
  if (!items.length) return [];
  const open = load(id) === "true";
  const head = element("button", { type: "button", className: "section-head", ariaExpanded: String(open), dataset: { key: id } },
    element("span", {}, title), element("span", { className: "count" }, String(items.length)));
  head.addEventListener("click", () => { save(id, !open); renderSidebar(); });
  return [head, ...(open ? items.map((item) => sidebarButton(item, "row")) : [])];
}

function renderSidebar() {
  hideHoverCard();
  const shown = sidebarBots();
  const top = shown.filter((a) => a.primary || a.pinned);
  const rest = shown.filter((a) => !a.primary && !a.pinned);
  const chats = sidebarChats();
  const nodes = [];
  if (top.length) nodes.push(element("div", { className: "pins", role: "group", ariaLabel: "Pinned bots" }, ...top.map((a) => sidebarButton(a, "tile"))));
  if (top.length && rest.length) nodes.push(element("hr", { className: "rail-divider" }));
  nodes.push(...rest.map((a) => sidebarButton(a, "row")));
  if (!view.bots.length) nodes.push(addFirstButton());
  if (chats.length) nodes.push(element("p", { className: "nav-head" }, element("span", {}, "Groups and channels")), ...chats.map((chat) => sidebarButton(chat, "row")));
  nodes.push(...foldedRows("hidden-open", "Hidden bots", view.bots.filter((bot) => bot.hidden)),
    ...foldedRows("archived-open", "Archived", view.chats.filter((chat) => chat.archived)));
  const list = document.getElementById("assistants");
  keepFocus(list, () => list.replaceChildren(...nodes));
  document.getElementById("status").textContent = statusText();
  document.getElementById("crew-size").textContent = crewSize(view.bots.length);
  renderPlaces();
}

// What Crewdy hears and an error of its own stay in view. Else what needs the person comes first, then what works.
function statusText() {
  const line = view.lines[STATUS];
  const isOfBot = view.bots.some(({ name }) => [" is working", " asks: ", ": "].some((end) => line.startsWith(name + end)));
  if (!isOfBot && !IDLE_LINES.includes(line)) return line;
  const [asks] = view.approvals;
  if (asks) return `${nameOf(asks.bot)} needs you`;
  const busy = [...view.bots, ...view.chats].find(isBusy);
  return busy ? `${busy.name} is working` : line;
}

// Tasks and Pages, above the bots.
function renderPlaces() {
  for (const button of document.querySelectorAll("#places button")) {
    if (button.dataset.screen === screen) button.setAttribute("aria-current", "page");
    else button.removeAttribute("aria-current");
  }
  const count = document.getElementById("needs-count");
  count.hidden = !view.needs;
  count.textContent = String(view.needs);
  document.getElementById("open-tasks").ariaLabel = view.needs ? `Tasks, ${view.needs} need you` : "Tasks";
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
    element("p", { className: "hover-head" }, face(assistant, "small"), element("span", {}, assistant.name)),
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
let sent = Promise.resolve();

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
  // After four weeks a date says more than a number of weeks.
  return gone < 2419200 ? `${Math.floor(gone / 604800)}w` : new Date(seconds * 1000).toLocaleDateString([], { month: "short", day: "numeric" });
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
  return `${date.toLocaleDateString([], { weekday: "short", month: "short", day: "numeric", ...(sameYear ? {} : { year: "numeric" }) })}, ${clock}`;
}

// A reply that ends with a question shows the question as the title of its choice card, not twice.
function splitQuestion(answer) {
  const text = answer.trim();
  if (!text.endsWith("?")) return { body: text, question: "" };
  const match = text.match(/^([\s\S]*?[.!?\n])?\s*([^.!?\n]*\?)$/);
  if (!match) return { body: "", question: text };
  return { body: (match[1] ?? "").trim(), question: match[2].trim() };
}

// In a group a prompt with no mention goes to the lead bot, so an answer to another bot names it.
const mentionFor = (assistant, bot) => (isChat(assistant) && bot.id !== assistant.bots[0] ? `@${bot.name} ` : "");

function writeTo(assistant, bot) {
  const box = promptBox();
  if (!box.value) box.value = mentionFor(assistant, bot);
  box.focus();
  box.setSelectionRange(box.value.length, box.value.length);
  renderComposer(assistant, false);
}

function choiceCard(assistant, exchange, active) {
  const speaker = speakerOf(assistant, exchange);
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
    ...exchange.choices.map((choice, index) => option(CHOICE_KEYS[index], choice, () => send(assistant, mentionFor(assistant, speaker) + choice))),
    option(String.fromCharCode(65 + exchange.choices.length), "Something else", () => writeTo(assistant, speaker), "other"));
}

const ICONS = {
  copy: "M8 8h10a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-8a2 2 0 0 1-2-2zM16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2",
  check: "M5 12.5 10 17 19 7",
  close: "m6 6 12 12M18 6 6 18",
  speak: "M4 10v4h3l5 4V6L7 10zM16 9a4 4 0 0 1 0 6M18.5 6.5a7.5 7.5 0 0 1 0 11",
  tool: "m5 7 5 5-5 5M13 17h6",
  pencil: "m14.5 6 3.5 3.5L9 18.5l-4.5 1 1-4.5z",
  globe: "M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16M4 12h16M12 4c-5 5-5 11 0 16 5-5 5-11 0-16",
  find: "M10.5 5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11M15 15l4.5 4.5",
  note: "M7 4h10v16l-5-4-5 4z",
  app: "M5 5h5.5v5.5H5zM13.5 5H19v5.5h-5.5zM5 13.5h5.5V19H5zM13.5 13.5H19V19h-5.5z",
  alert: "M12 4 3 20h18zM12 10v4M12 17v.1",
  asked: "m15 14 5-5-5-5M20 9H10a6 6 0 0 0-6 6v5",
  back: "m14 6-6 6 6 6",
  page: "M7 4h7l4 4v12H7zM14 4v4h4",
  task: "m8.5 12.5 2.5 2.5 5-6M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16",
  picture: "M6 5h12a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2zM4 16l4.5-4.5L16 19M14 13.5l2-2 4 4M14.5 9h.1",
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
  // The card of the approval has its own time, which goes to zero.
  const clock = turn.status === "waiting" ? "" : element("span", { className: "elapsed" });
  if (clock) clock.dataset.since = String(turn.time);
  const text = { waiting: `${assistant.name} waits for your approval`, paused: `Paused. ${assistant.name} answers you first, then continues.` }[turn.status] ?? `${assistant.name} is working`;
  const node = element("div", { className: "reply waiting" },
    element("span", { className: "dots", ariaHidden: "true" }, element("i"), element("i"), element("i")),
    text, clock);
  // A turn with a sign of life is not slow. Many tasks take minutes.
  if (turn.status === "working" && !turn.calls?.length) node.append(element("span", { className: "slow" }, "No reply yet. You can stop it and try again."));
  if (clock) tickClock(clock);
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
const REFUSED_BY = { you: "Refused by you", rule: "Refused by a rule", "no answer": "Refused, because no answer came in time", Crewdy: "Refused, because a side chat only reads" };
// A turn with more tools than this shows the last ones, and a button for the rest.
const CALLS_SHOWN = 5;
const openCalls = new Set();
const allCalls = new Set();

const firstLine = (text) => text.trim().split("\n", 1)[0];

function whoText(call) {
  if (!call.who) return "";
  if (call.output.startsWith("The person changed your message on the card.")) return "You changed this message, then sent it";
  return (call.status === "refused" ? REFUSED_BY : ALLOWED_BY)[call.who] ?? `Decided by ${call.who}`;
}

// Crewdy's own tools get their input as JSON. The chat and the log show it in words.
const OWN_TOOLS = {
  remember: (input) => ["Remember", input.text],
  forget: () => ["Forget a memory"],
  recall: (input) => ["Search memories", input.query],
  create_routine: (input) => ["Make a routine", [input.name, input.at ? onceText(String(input.at)) : input.schedule && scheduleText(String(input.schedule))].filter(Boolean).join(", ")],
  create_reminder: (input) => ["Set a reminder", [input.text, input.at && atText(String(input.at))].filter(Boolean).join(", ")],
  list_routines: () => ["List routines"],
  pause_routine: (input) => [input.on ? "Resume a routine" : "Pause a routine"],
  create_tracker: (input) => ["Watch a page", [input.name, input.schedule && scheduleText(String(input.schedule))].filter(Boolean).join(", ")],
  pdf_fields: (input) => ["Read a form", input.file],
  pdf_fill: (input) => ["Fill in a form", input.file],
  create_task: (input) => ["Add a task", input.title],
  update_task: (input) => ["Update a task", [TASK_STATES[input.state], input.message].filter(Boolean).join(": ")],
  list_tasks: () => ["List tasks"],
  create_page: (input) => ["Make a page", input.title],
  update_page: (input) => ["Change a page", input.title],
  read_page: () => ["Read a page"],
  list_pages: () => ["List pages"],
  notify_user: (input) => ["Tell you something", input.text],
  ask_bot: (input) => ["Ask another bot", [input.bot, input.task].filter(Boolean).join(": ")],
  wait_for_bot: () => ["Wait for another bot"],
  create_skill: (input) => ["Save a skill", input.name && `/${input.name}`],
  create_bot: (input) => ["Make a new bot", input.name],
  ...BROWSER_TOOLS,
};
const TASK_STATES = { working: "Working", needs_input: "Needs you", review: "Ready for review", failed: "Failed", resolved: "Done" };

// The tools of the agents, in words, with an icon.
const AGENT_TOOLS = {
  Shell: ["Command", "tool"], Read: ["Read a file", "page"], "Edit files": ["Change a file", "pencil"], Search: ["Search", "find"],
  WebFetch: ["Open a page", "globe"], WebSearch: ["Search the web", "globe"], Grep: ["Search in files", "find"], Glob: ["Find files", "find"],
};
const OWN_ICONS = [[/^browser_|_tracker$/, "globe"], [/^request_login$/, "alert"], [/^pdf_|_page|_pages$/, "page"], [/_routines?$|_reminder$/, "clock"], [/_tasks?$/, "task"], [/_bot$/, "asked"], [/./, "note"]];

function toolIcon(name) {
  if (appTool(name)) return "app";
  if (Object.hasOwn(OWN_TOOLS, name)) return OWN_ICONS.find(([pattern]) => pattern.test(name))[1];
  return AGENT_TOOLS[name]?.[1] ?? "app";
}

function toolWords({ name, input }) {
  if (appTool(name)) return appToolWords(name, input);
  if (!Object.hasOwn(OWN_TOOLS, name)) return { name: AGENT_TOOLS[name]?.[0] ?? name, text: String(input ?? ""), more: [["Input", String(input ?? "")]] };
  let fields = {};
  try { fields = Object(JSON.parse(input)); } catch { /* The name of the tool still says enough. */ }
  // The model wrote these fields, so each one can have any type.
  const [label, text] = OWN_TOOLS[name](fields);
  const more = [["You said", fields.evidence], ["Instruction", fields.instruction], ["Page", fields.url], ["What to look for", fields.condition], ["Text", fields.body],
    ["Role", fields.role], ["Description", fields.description], ["Instructions", fields.instructions]];
  return { name: label, text: String(text ?? ""), more: more.filter(([, value]) => value).map(([part, value]) => [part, String(value)]) };
}

function callNode(turn, call) {
  const key = `${turn.id}:${call.id}`;
  const status = turn.status === "waiting" && call.status === "running" ? "Waiting" : CALL_STATUS[call.status] ?? call.status;
  const words = toolWords(call);
  const summary = element("summary", { dataset: { key: `call-${call.id}` } },
    icon(toolIcon(call.name)), element("span", { className: "call-name" }, words.name),
    element("span", { className: "call-input" }, firstLine(words.text)),
    element("span", { className: `call-status ${call.status}` }, status));
  const block = (label, text) => element("div", { className: "call-part" }, element("p", { className: "call-label" }, label), element("pre", {}, text));
  const who = whoText(call);
  const node = element("details", { className: "call", open: openCalls.has(key) }, summary,
    element("div", { className: "call-body" }, ...words.more.map(([label, text]) => block(label, text)),
      call.output ? block("Output", appOutput(call)) : "",
      who ? element("p", { className: "call-who" }, who) : ""));
  // Saved on the click, not on the later toggle event, so a redraw between them keeps the new state.
  summary.addEventListener("click", () => {
    if (node.open) return openCalls.delete(key);
    openCalls.add(key);
    // At the end of the chat, the end stays in view when a call opens, as far as the call itself stays in view too.
    if (stickToEnd) node.addEventListener("toggle", () => showEnd(node), { once: true });
  });
  const page = pageOfCall(call);
  const reminder = reminderOf(turn, call);
  if (!page && !reminder) return node;
  // Beside the summary and not in it, because a button in a button does not work with a screen reader.
  const open = element("button", { type: "button", className: "push open-page", dataset: { key: `page-${call.id}` } }, page ? "Open page" : "Undo");
  open.addEventListener("click", () => (page ? openLibrary(page) : undoReminder(reminder)));
  return element("div", { className: "call-line" }, node, open);
}

// The reminder that a bot made with this call, while it still waits. The bot asked nobody, so the chat has an Undo.
function reminderOf(turn, { name, status, output }) {
  const id = status === "done" && name === "create_reminder" ? Number(output.match(/^Made reminder (\d+)/)?.[1] ?? 0) : 0;
  if (!id) return null;
  if (!lists.has(listName("list_routines", turn.bot))) loadList("list_routines", turn.bot, { bot: turn.bot });
  return listOf("list_routines", turn.bot)?.find((item) => item.id === id && item.on) ?? null;
}

async function undoReminder(reminder) {
  if (!await runCommand("delete_routine", { id: reminder.id })) return;
  await loadList("list_routines", reminder.bot, { bot: reminder.bot });
  toast("The reminder is gone");
}

const remindersIn = (turn) => (turn.calls ?? []).map((call) => reminderOf(turn, call)?.id ?? "").join("|");

// The page that a bot made or changed with this call, or 0. The gateway gives the number of a new page in its answer.
function pageOfCall({ name, status, input, output }) {
  if (status !== "done") return 0;
  if (name === "create_page") return Number(output.match(/^Made page (\d+)/)?.[1] ?? 0);
  if (name !== "update_page") return 0;
  try { return Number(JSON.parse(input).id) || 0; } catch { return 0; }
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
  account: "This changes an account or a sign-in, so Crewdy asks you each time.",
  form: "This sends a form to the site, so Crewdy asks you each time.",
};

async function decide(approval, decision, card, after) {
  for (const button of card.querySelectorAll("button")) button.disabled = true;
  try {
    await invoke("decide_approval", { id: approval.id, decision, ...(approval.fields.length && decision === "once" ? { changes: changesOf(approval) } : {}) });
    forgetCard(approval);
    if (decision === "always") forgetRules();
  } catch (error) {
    if (approval.fields.length) cardDraft(approval).error = String(error);
    else toast(String(error));
    for (const button of card.querySelectorAll("button")) button.disabled = false;
    redraw();
  }
  await refresh();
  after?.();
}

// What "always" covers: the command on the card, or a web site.
function alwaysLabel(approval) {
  if (approval.tool === "Shell") return "Always allow this command";
  if (["WebFetch", "browser_open"].includes(approval.tool)) return `Always allow ${approval.rule.split(": ").pop()}`;
  return "Always allow this";
}

// The schedule of a routine in words, with the exact fields after it.
function approvalDetail({ tool, detail }) {
  if (!["create_routine", "pause_routine", "create_tracker"].includes(tool)) return detail;
  // The first line is the name, which the bot chose.
  return detail.replace(/^(.*\n)When: (.+)$/m, (line, name, schedule) => {
    const at = schedule.match(/^Once, (.+)$/)?.[1];
    const words = at ? onceText(at) : scheduleText(schedule);
    return words === schedule ? line : `${name}When: ${words} (${at ?? schedule})`;
  });
}

// The person looks at the filled form in their own PDF program before they say yes.
function showFileButton({ id }) {
  const node = element("button", { type: "button", className: "push approval-file", dataset: { key: `${id}-file` } }, "Show the filled form");
  node.addEventListener("click", () => runCommand("show_approval_file", { id }));
  return node;
}

// after runs when the answer is in, for a screen that must put the focus in a new place.
function approvalCard(assistant, approval, after) {
  const expires = element("span", { className: "expires muted" });
  expires.dataset.until = String(approval.expires);
  tickExpiry(expires);
  const card = element("div", { className: "approval", role: "group", ariaLabel: `${assistant.name} asks: ${approval.title}` });
  const button = (decision, label, tone, title = "") => {
    const node = element("button", { type: "button", className: `push ${tone}`, title, dataset: { key: `${approval.id}-${decision}` } }, label);
    node.addEventListener("click", () => decide(approval, decision, card, after));
    return node;
  };
  card.append(
    element("div", { className: "approval-head" }, icon("alert"), element("p", { className: "approval-title" }, approval.title), expires),
    approval.fields.length ? draftFields(approval) : element("pre", { className: "approval-detail", tabIndex: 0, ariaLabel: "The exact action" }, approvalDetail(approval)),
    approval.has_file ? showFileButton(approval) : "",
    ...(approval.sensitive ? [element("p", { className: "approval-why" }, `${SENSITIVE[approval.sensitive] ?? "Crewdy asks you each time for this."}${approval.fields.length ? " You can change it first." : ""}`)] : []),
    approval.warnings.length ? element("div", { className: "approval-warnings", role: "note" }, element("p", {}, "Check this before you answer"),
      element("ul", {}, ...approval.warnings.map((text) => element("li", {}, text)))) : "",
    element("div", { className: "buttons" },
      button("refuse", "Refuse", ""),
      ...(approval.rule ? [button("always", alwaysLabel(approval), "", `Allow ${appRule(approval.rule) || approval.rule}. You can change it in Rules.`)] : []),
      // A step with a high price gets no button that stands out, so nobody clicks it out of habit.
      button("once", approval.fields.length ? "Send" : "Allow once", approval.sensitive === "delete" ? "danger" : approval.sensitive ? "" : "default")),
    spokenHint(approval));
  return card;
}

// What to do when the agent of a bot is not ready.
function agentFix(assistant) {
  const harness = view.harnesses.find((item) => item.id === assistant.harness);
  return harness && ["missing", "signed_out"].includes(harness.status) ? harness.fix : "";
}

// The command that a fix names, so one click copies it.
const commandIn = (fix) => fix.match(/^Run (.+?) in (?:a terminal|the Crewdy folder)/)?.[1];
const copyCommand = (command) => copyText(command).then((copied) => copied && toast(`Copied: ${command}`));

const routineId = (turn) => Number(turn.origin.slice(ROUTINE.length));

function routineLabel(turn) {
  if (!lists.has(listName("list_routines", turn.bot))) loadList("list_routines", turn.bot, { bot: turn.bot });
  const routine = listOf("list_routines", turn.bot)?.find((item) => item.id === routineId(turn));
  // The message below has the text of a reminder.
  if (routine?.kind === "reminder") return ROUTINE_KINDS.reminder[0];
  return routine ? `${ROUTINE_KINDS[routine.kind]?.[0] ?? "Routine"}: ${routine.name}` : "Routine";
}

// A routine has this line in the place of a prompt. It opens the routine in the details.
function routineLine(turn) {
  const button = element("button", { type: "button", title: "Show the routines", dataset: { key: `m${turn.id}-routine` } }, icon("clock"), routineLabel(turn));
  button.addEventListener("click", () => { setCollapsed("details", false); chooseTab("Routines", false); });
  return element("p", { className: "routine-line" }, button);
}

// The turns that start again now. A redraw makes a new button, and it must not send the prompt a second time.
const retrying = new Set();

// `retry` starts the turn again. Only the last turn has it.
function errorNode(assistant, turn, retry) {
  const fix = turn.status === "failed" ? agentFix(assistant) : "";
  const command = commandIn(fix);
  const again = retry ? action("Try again", async () => {
    retrying.add(turn.id);
    again.disabled = true;
    // The person can have signed in since the last look at the agent.
    if (agentFix(assistant)) await checkAgents();
    try { await invoke("retry", { turn: turn.id }); } catch (error) { toast(String(error)); }
    await retry();
    // With a new turn on its way, the button is gone by now.
    retrying.delete(turn.id);
    for (const button of document.querySelectorAll(`[data-key="again-${turn.id}"]`)) button.disabled = false;
  }) : "";
  if (again) Object.assign(again, { disabled: retrying.has(turn.id) }).dataset.key = `again-${turn.id}`;
  return element("div", { className: `turn-error${fix ? " is-wait" : ""}` }, icon("alert"),
    element("div", {}, element("p", {}, turn.error || (turn.status === "interrupted" ? "This turn stopped before the end." : `${assistant.name} could not answer.`)),
      fix && fix !== turn.error ? element("p", { className: "muted" }, fix) : "",
      retry && turn.calls?.length ? element("p", { className: "muted" }, ranText(turn)) : "",
      command || retry ? element("div", { className: "error-acts" }, command ? action("Copy the command", () => copyCommand(command)) : "", again) : ""));
}

// A bot gave this turn to another bot of the group. Its words are no words of the person.
function askedLine(turn, speaker) {
  return element("p", { className: "asked-line", title: turn.prompt }, icon("asked"), element("span", {}, `${nameOf(askerId(turn))} asked ${speaker.name}: ${turn.prompt}`));
}

const count = new Intl.NumberFormat();

// The agent, the model, the time, and the tokens of a reply. It shows on hover and on keyboard focus.
function metaText(turn) {
  return [turn.harness, turn.model, clock.format(new Date((turn.answered || turn.time) * 1000)),
    turn.tokens ? `${count.format(turn.tokens.input)} tokens in, ${count.format(turn.tokens.output)} out` : ""].filter(Boolean).join(" · ");
}

function replyNode(assistant, turn, body, final, actions) {
  return element("div", { className: `message them${final ? " latest" : ""}`, dataset: { key: `m${turn.id}-them` } },
    element("div", { className: "reply" }, ...markdown(body, MARKDOWN_ACTIONS)),
    element("div", { className: "acts" },
      actionButton("copy", "Copy", (button) => copyText(turn.answer, button)),
      actionButton("speak", "Read aloud", () => invoke("speak_text", { bot: assistant.id, text: turn.answer }).catch((error) => toast(String(error)))),
      actions ? toMainButton(turn, actions) : "",
      element("span", { className: "meta" }, metaText(turn))));
}

function toMainButton(turn, { toMain }) {
  const button = element("button", { type: "button", className: "to-main", title: "Put this answer in the text box of the main chat" }, "Send to the main chat");
  button.addEventListener("click", () => toMain(turn.answer));
  return button;
}

// The parts of one turn, top to bottom: the prompt, the tools, the reply, and what waits for the person. `actions` has what
// the buttons do in a side chat.
function turnParts(assistant, turn, { label, final, approvals, again, actions, retry = null }) {
  const speaker = speakerOf(assistant, turn);
  const parts = label ? [element("p", { className: "time" }, label)] : [];
  if (isNote(turn)) return [...parts, element("p", { className: "note-line" }, turn.answer)];
  if (isRoutine(turn)) parts.push(routineLine(turn));
  else if (askerId(turn)) parts.push(askedLine(turn, speaker));
  else if (outsideName(turn)) parts.push(outsideLine(turn, speaker));
  else if (isIdea(turn)) parts.push(ideaLine(turn, speaker));
  else if ((turn.prompt || turn.attached.length) && !again) {
    parts.push(element("div", { className: "message you", dataset: { key: `m${turn.id}-you` } },
      turn.prompt ? element("p", { className: "bubble you" }, ...bubbleParts(turn.prompt)) : "",
      turn.attached.length ? fileRow(turn.bot, turn.attached) : "",
      element("div", { className: "acts" },
        turn.prompt ? actionButton("copy", "Copy", (button) => copyText(turn.prompt, button)) : "",
        actionButton("again", "Send again", () => (actions ? actions.resend(turn.prompt) : send(assistant, turn.prompt, turn.attached.length ? { again: turn.id } : {}))))));
    if (isFromPhone(turn)) parts.push(element("p", { className: "from-phone" }, "From your phone"));
  }
  const open = isOpen(turn);
  const took = !open && (turn.prompt || turn.attached.length) && turn.answer && turn.answered >= turn.time ? `Replied in ${duration(turn.answered - turn.time)}` : "";
  if (isChat(assistant)) parts.push(element("p", { className: "speaker" }, avatar(speaker, "small"), element("span", { className: "name" }, speaker.name), element("span", { className: "muted" }, took)));
  else if (took) parts.push(element("p", { className: "took" }, took));
  if (turn.calls?.length) parts.push(callList(turn));
  if (open) {
    // showLive fills this from the stream events, with no redraw of the turn.
    if (turn.status !== "queued") parts.push(element("div", { className: "message them live", hidden: true }, element("div", { className: "reply" })));
    // The card says that the bot waits.
    parts.push(...(approvals.length ? approvals.map((approval) => approvalCard(speaker, approval)) : [waitingNode(speaker, turn)]));
    return parts;
  }
  const choices = turn.answer && turn.choices?.length ? turn.choices : null;
  const body = choices ? splitQuestion(turn.answer).body : turn.answer;
  if (body) parts.push(replyNode(speaker, turn, body, final, actions));
  if (turn.made.length) parts.push(madeFiles(turn));
  if (turn.error || ENDED_BADLY.includes(turn.status)) parts.push(errorNode(speaker, turn, retry));
  parts.push(...madeBots(turn).map(madeBotCard));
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
    const key = JSON.stringify([assistant, isChat(assistant) || Boolean(photoOf(assistant))]);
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
  const bad = badTurn(assistant);
  const retry = () => { stickToEnd = true; return refresh(); };
  const today = new Date().toDateString();
  const seen = new Set();
  let before = 0;
  let above = null;
  let place = log.complete ? box.firstElementChild : box.querySelector(":scope > .older").nextElementSibling;
  for (const turn of turns) {
    const final = turn === last;
    const approvals = isOpen(turn) ? view.approvals.filter((approval) => approval.exchange === turn.id) : [];
    const speaker = speakerOf(assistant, turn);
    const again = isChat(assistant) && above !== null && samePrompt(above, turn);
    const people = isChat(assistant) && [again, speaker.name, speaker.avatar, speaker.mascot?.color, photoOf(speaker) !== null, assistant.bots[0], askerId(turn) && nameOf(askerId(turn))];
    const context = [before, final, turn === bad, final && sending, today, assistant.name, final && agentFix(speaker), allCalls.has(turn.id), approvals.map(approvalKey), isRoutine(turn) && routineLabel(turn), remindersIn(turn), appNamesIn(turn), madeBots(turn).map(({ id, name, role }) => [id, name, role]), people].join("|");
    let row = rows.get(turn.id);
    if (!row) rows.set(turn.id, row = { node: element("div", { className: "turn", dataset: { turn: String(turn.id) } }) });
    // An older turn is the same object at each refresh, so most rows end at this test.
    if (row.turn !== turn || row.context !== context) {
      // The text of an open turn comes from the stream, so a new draft does not build the turn again.
      const json = JSON.stringify(isOpen(turn) ? { ...turn, answer: "" } : turn);
      if (row.json !== json || row.context !== context) {
        const parts = turnParts(assistant, turn, { label: timeLabelFor(turn, before), final, approvals, again, retry: turn === bad ? retry : null });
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
    above = turn;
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
const isReadBack = (last) => Boolean(last && !isOpen(last) && last.choices?.includes(MEMORIES_OK));

// What the bot wants to remember from this chat, below the last turn.
function patchProposals(box, assistant, last) {
  // One question of the interview covers all of its memories.
  const open = isReadBack(last) ? [] : view.proposals.filter((memory) => memory.source === assistant.id);
  const old = box.querySelector(":scope > .proposals");
  const signature = JSON.stringify(open);
  if ((old?.dataset.signature ?? "[]") === signature) return false;
  if (!open.length) { old.remove(); return true; }
  const who = isChat(assistant) ? "your crew" : assistant.name;
  const node = old ?? element("div", { className: "proposals", role: "group", ariaLabel: `What ${who} wants to remember` });
  node.dataset.signature = signature;
  const next = () => (box.querySelector(".proposals .default") ?? promptBox()).focus();
  keepFocus(node, () => node.replaceChildren(element("p", { className: "section" }, `Can ${who} remember this?`), ...open.map((memory) => proposalCard(memory, next))));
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
  if (chat === aside.id) return streamAside();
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
const CHAT_STARTERS = ["Who does what here?", "Make a plan together"];

function emptyChat(assistant) {
  // Starters fill the text box and do not send, so the person can change the words first.
  const starters = (isChat(assistant) ? CHAT_STARTERS : STARTERS).map((text) => {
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
    face(assistant, "large"),
    element("p", { className: "empty-name" }, assistant.name),
    isChat(assistant) && assistant.purpose ? element("p", {}, assistant.purpose) : "",
    element("p", {}, isChat(assistant) && !assistant.has_word ? "Type a prompt below. Use @ and a name to choose who answers."
      : `Say "${assistant.name}", then your prompt. Or type it below.`),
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
  const add = element("button", { type: "button", className: "push default" }, first ? "Add your first bot" : "Add a bot");
  add.addEventListener("click", () => openAddBot());
  const setup = element("button", { type: "button", className: "push" }, "Check your setup");
  setup.addEventListener("click", openSetup);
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
        element("div", { className: "welcome-acts" }, add, setup),
        linkButton("Import a bot from another app", openImport))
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

function showEnd(node) {
  const box = document.getElementById("messages");
  if (box.contains(node)) box.scrollTop += Math.min(box.scrollHeight - box.scrollTop - box.clientHeight, node.getBoundingClientRect().top - box.getBoundingClientRect().top - 32);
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
  const { name } = speakerOf(assistant, turn);
  const line = {
    done: `${name} replied: ${turn.answer.slice(0, HEARD_LIMIT)}`,
    waiting: `${name} waits for your approval`,
    failed: `${name} could not answer. ${turn.error}`,
    interrupted: `${name} stopped. ${turn.error}`,
  }[turn.status];
  if (line) document.getElementById("announcer").textContent = line;
}

function renderChat(assistant) {
  document.getElementById("title").replaceChildren(face(assistant, "small"), assistant.name);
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
  renderInterviewBar(assistant);
  renderComposer(assistant, changedBot);
  announce(assistant);
  chatBot = assistant.id;
}

// A bar above the text box, or more lines in it, take room from the chat. The end of the chat stays in view.
new ResizeObserver(() => {
  const box = document.getElementById("messages");
  if (stickToEnd) box.scrollTop = box.scrollHeight;
}).observe(document.getElementById("messages"));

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
  const assistant = currentChat();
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
  if (isAside(chat)) return openAsideMessage(chat, id);
  await openPage(chat);
  const assistant = currentChat();
  if (assistant?.id !== chat) return toast("This chat is not here any more");
  try {
    while (log.chat === chat && !log.complete && log.turns[0].id > id) await readOlder(chat);
  } catch (error) { return toast(String(error)); }
  if (view.page !== chat) return;
  stickToEnd = false;
  patchThread(document.getElementById("messages"), assistant);
  const node = rows.get(id)?.node;
  if (!node) return toast("This message is not here any more");
  markFound(node);
}

function markFound(node) {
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

// The turn that Try again starts again. In a group each bot that got the last prompt counts.
function badTurn(assistant) {
  const last = lastTurn(assistant);
  return last && historyOf(assistant).findLast((turn) => (turn === last || samePrompt(turn, last)) && ENDED_BADLY.includes(turn.status));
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
  // Tasks shows each approval itself, and another screen covers the open chat.
  const others = [...(screen === "tasks" ? [] : view.approvals), ...loginAsks()].filter((ask) => !showsChat(ask.chat)).sort((a, b) => a.created - b.created);
  bar.hidden = !others.length;
  if (!others.length) return;
  const names = new Set(others.map((approval) => approval.bot));
  const name = botOf(others[0].bot)?.name ?? "A bot";
  bar.querySelector(".label").textContent = names.size > 1 ? `${names.size} bots wait for your approval` : `${name} waits for your approval: ${others[0].title}`;
  bar.dataset.chat = others[0].chat;
}
document.getElementById("needs-bar").addEventListener("click", (event) => openChat(event.currentTarget.dataset.chat));

// An urgent line goes away when its chat opens, or when the approval that it was about has its answer.
function tidyNotices() {
  for (const node of document.querySelectorAll(".notice.urgent")) {
    const waits = view.approvals.some((approval) => approval.chat === node.dataset.chat);
    if (showsChat(node.dataset.chat) || (node.dataset.waits && !waits)) node.remove();
    else if (waits) node.dataset.waits = "true";
  }
}

// A line from a bot in another chat. An urgent one stays until the person closes it.
const NOTICE_MS = 8000;
const NOTICES_SHOWN = 3;

function showNotice({ chat, title, text, level }) {
  // The open chat shows the same thing itself.
  if (chat && showsChat(chat) && document.hasFocus()) return;
  const list = document.getElementById("notices");
  const node = element("div", { className: `notice ${level}`, dataset: { chat } });
  const same = [...list.children].find((old) => old.dataset.chat === chat && old.querySelector(".notice-text").textContent === title + text);
  same?.remove();
  const open = element("button", { type: "button", className: "notice-text" }, element("span", { className: "notice-title" }, title), element("span", { className: "muted" }, text));
  open.addEventListener("click", () => { node.remove(); openChat(chat); });
  const close = element("button", { type: "button", className: "close", ariaLabel: "Close" }, icon("close"));
  close.addEventListener("click", () => node.remove());
  node.append(open, close);
  list.append(node);
  // An urgent line stays longest.
  while (list.children.length > NOTICES_SHOWN) (list.querySelector(".notice:not(.urgent)") ?? list.firstElementChild).remove();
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
  const hears = view.listening && view.models;
  voice.classList.toggle("paused", !hasText && !hears);
  voice.disabled = sending;
  voice.ariaPressed = hasText ? null : String(hears);
  const label = hasText ? "Send (Return)" : !view.models ? NO_MODELS : view.listening ? "Crewdy listens for wake names. Click to pause." : "Wake names are paused. Click to listen again.";
  voice.title = label;
  voice.ariaLabel = hasText ? "Send" : "Listening";
  const turn = lastTurn(assistant);
  const asks = !isOpen(turn) && turn?.choices?.length > 0;
  document.getElementById("stop").hidden = !isBusy(assistant);
  document.getElementById("stop").title = isChat(assistant) ? `Stop the work in ${assistant.name}` : `Stop ${assistant.name}`;
  box.placeholder = asks && !mentionFor(assistant, speakerOf(assistant, turn)) ? "Type your answer, or talk about something else" : promptHint(assistant);
  const dictate = document.getElementById("dictate");
  dictate.title = `Talk to ${assistant.name} now, with no wake word`;
  dictate.ariaLabel = dictate.title;
}

// In a group the hint says who answers a message with no mention.
function promptHint(assistant) {
  const busy = isBusy(assistant);
  if (!isChat(assistant)) return busy ? `Add a message. ${assistant.name} reads it next.` : `Ask ${assistant.name} anything`;
  const lead = nameOf(assistant.bots[0]);
  const start = busy ? "Add a message." : `Message ${assistant.name}.`;
  return assistant.bots.length > 1 ? `${start} With no @name, it goes to ${lead}.` : `${start} It goes to ${lead}.`;
}

// The IDs of new files, or of an old turn that has files, go with the text.
async function send(assistant, text, extra = {}) {
  if (sending || !(text.trim() || extra.files || extra.again)) return;
  sending = true;
  stickToEnd = true;
  redraw();
  try {
    const asked = invoke("send_prompt", { bot: assistant.id, text, ...extra });
    sent = asked.catch(() => {});
    await asked;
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

// The bot or the chat on screen.
function currentChat() {
  return view ? pageOf(view.page) : undefined;
}

async function sendTyped() {
  const assistant = currentChat();
  const box = promptBox();
  const { files } = attached;
  if (files.some((file) => file.waiting)) {
    await attached.last;
    // The person can be in another chat by now, or press Return again.
    if (attached.files !== files) return;
  }
  if (!assistant || (!box.value.trim() && !files.length)) return;
  const typed = box.value;
  box.value = "";
  attached.files = [];
  renderAttachments();
  fitPrompt();
  drawSuggestions();
  if (btwOf(typed) !== null && !lists.has(listName("list_skills", ""))) await loadList("list_skills", "", {});
  const question = hasBtwSkill(assistant) ? null : btwOf(typed);
  // A person can type the next message before Crewdy has the last one.
  while (question === null && sending) await sent;
  if (!(await (question === null ? send(assistant, ...withFiles(typed, files)) : askBtw(assistant.id, question)))) {
    // The person can have typed more by now, and that text stays.
    box.value = [typed, box.value].filter(Boolean).join("\n");
    attached.files = [...files, ...attached.files];
    renderAttachments();
    fitPrompt();
    renderComposer(assistant, false);
  }
}

// The list above the text box: the bots of a group after @, and the skills of a bot after / at the start.
const suggest = { list: document.getElementById("suggest"), items: [], active: 0, closed: false };

// The skills that a prompt here can run. With no mention, a prompt in a group goes to the lead bot.
function skillsFor(assistant) {
  const bot = isChat(assistant) ? assistant.bots[0] : assistant.id;
  return (listOf("list_skills", "") ?? []).filter((skill) => skill.on && (!skill.bots.length || skill.bots.includes(bot)));
}

// A skill of the person with this name goes first.
const hasBtwSkill = (assistant) => skillsFor(assistant).some((skill) => skill.name === BTW.name);

function suggestions(assistant) {
  const box = promptBox();
  if (box.selectionStart !== box.selectionEnd) return [];
  const before = box.value.slice(0, box.selectionStart);
  const slash = before.match(/^\/(\S*)$/)?.[1];
  if (slash !== undefined) {
    if (!lists.has(listName("list_skills", ""))) loadList("list_skills", "", {});
    const fill = (name) => () => replaceTyped(before.length, `/${name} `);
    const found = skillsFor(assistant).filter((skill) => skill.name.startsWith(slash.toLowerCase()));
    const lead = () => element("span", { className: "lead" }, "/");
    const own = BTW.name.startsWith(slash.toLowerCase()) && !hasBtwSkill(assistant) ? [{ lead: lead(), ...BTW, run: fill(BTW.name) }] : [];
    if (found.length || slash || !listOf("list_skills", "")) return [...found.map((skill) => ({ lead: lead(), name: skill.name, hint: skill.description, run: fill(skill.name) })), ...own];
    return [...own, { lead: lead(), name: "No skills for this chat yet", hint: "Open Settings to make one", run: () => openSettings("Skills") }];
  }
  if (!isChat(assistant) || assistant.bots.length < 2) return [];
  const typed = before.match(/(?:^|[\s(])@([^@\n]*)$/)?.[1];
  if (typed === undefined) return [];
  return assistant.bots.map(botOf).filter((bot) => bot?.name.toLowerCase().startsWith(typed.toLowerCase())).map((bot) => ({
    lead: avatar(bot, "small"), name: bot.name, hint: bot.id === assistant.bots[0] ? "Lead bot" : bot.role, run: () => replaceTyped(typed.length + 1, `@${bot.name} `) }));
}

// Puts text in the place of the last typed letters before the caret.
function replaceTyped(length, text) {
  const box = promptBox();
  box.setRangeText(text, box.selectionStart - length, box.selectionStart, "end");
  box.dispatchEvent(new Event("input", { bubbles: true }));
  box.focus();
}

function drawSuggestions() {
  const assistant = currentChat();
  const items = assistant && document.activeElement === promptBox() ? suggestions(assistant) : [];
  // Escape closes the list for this word only.
  if (!items.length) suggest.closed = false;
  suggest.items = suggest.closed ? [] : items;
  suggest.active = Math.min(suggest.active, Math.max(0, suggest.items.length - 1));
  suggest.list.hidden = !suggest.items.length;
  suggest.list.replaceChildren(...suggest.items.map((item, index) => {
    const row = element("li", { id: `suggest-${index}`, role: "option", ariaSelected: String(index === suggest.active) },
      item.lead, element("span", { className: "label" }, item.name), item.hint ? element("span", { className: "hint" }, item.hint) : "");
    // mousedown would take the focus from the text box, and the list would close before the click.
    row.addEventListener("mousedown", (event) => event.preventDefault());
    row.addEventListener("click", item.run);
    return row;
  }));
  promptBox().setAttribute("aria-activedescendant", suggest.items.length ? `suggest-${suggest.active}` : "");
  document.getElementById(`suggest-${suggest.active}`)?.scrollIntoView({ block: "nearest" });
}

// Returns true when the list used the key.
function suggestKey(event) {
  if (!suggest.items.length || event.isComposing || event.shiftKey) return false;
  const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
  if (step) suggest.active = (suggest.active + step + suggest.items.length) % suggest.items.length;
  else if (event.key === "Escape") suggest.closed = true;
  else if (event.key === "Enter" || event.key === "Tab") suggest.items[suggest.active].run();
  else return false;
  event.preventDefault();
  drawSuggestions();
  return true;
}

const plus = { button: document.getElementById("plus"), menu: document.getElementById("plus-menu") };

// The quick chat hides one of them.
const plusItems = () => [...plus.menu.querySelectorAll("button")].filter((button) => button.checkVisibility());

function setPlusMenu(open) {
  plus.menu.hidden = !open;
  plus.button.ariaExpanded = String(open);
  if (open) plusItems()[0].focus();
}

plus.button.addEventListener("click", () => setPlusMenu(plus.menu.hidden));
plus.menu.addEventListener("keydown", (event) => {
  const items = plusItems();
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
document.getElementById("pick-screen").addEventListener("click", () => { setPlusMenu(false); pickScreen(); });
document.getElementById("teach-task").addEventListener("click", async () => {
  setPlusMenu(false);
  const assistant = currentChat();
  if (!assistant) return;
  try {
    await invoke("dictate", { bot: assistant.id, task: true });
    toast(`Say the steps of the task. ${assistant.name} learns it.`);
  } catch (error) {
    toast(String(error));
  }
});
promptBox().addEventListener("paste", pasteFiles);
initDrop();

document.getElementById("stop").addEventListener("click", () => { const a = currentChat(); if (a) stopTurn(a); });
document.getElementById("composer").addEventListener("submit", (event) => { event.preventDefault(); sendTyped(); });
promptBox().addEventListener("input", () => { fitPrompt(); const a = currentChat(); if (a) renderComposer(a, false); suggest.active = 0; drawSuggestions(); });
promptBox().addEventListener("blur", drawSuggestions);
promptBox().addEventListener("click", drawSuggestions);
promptBox().addEventListener("keyup", (event) => { if (["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) drawSuggestions(); });
promptBox().addEventListener("keydown", (event) => {
  if (suggestKey(event)) return;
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
  const assistant = currentChat();
  if (!assistant) return;
  try { await invoke("dictate", { bot: assistant.id }); toast(`Talk to ${assistant.name} now`); } catch (error) { toast(String(error)); }
});
document.getElementById("share").addEventListener("click", async () => {
  const assistant = currentChat();
  if (!assistant) return;
  await openShare(assistant);
});
// With the focus outside a text field, the letter keys choose on the newest choice card.
document.addEventListener("keydown", (event) => {
  if (screen || event.metaKey || event.ctrlKey || event.altKey || event.target.closest("input, textarea, select, [contenteditable], dialog")) return;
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
    avatar(assistant, "large"), pencil, element("span", { className: "tip", ariaHidden: "true" }, "Edit avatar"));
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
  // Stop ends the work in this chat only.
  const elsewhere = ["working", "waiting"].includes(state) && !isBusy(assistant);
  const words = element("span", { className: "text" }, element("p", { className: "label" }, label), element("p", { className: "muted" }, elsewhere ? "In a group or a channel" : text));
  if (["working", "waiting"].includes(state) && !elsewhere) {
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
    .then((harnesses) => { view.harnesses = harnesses; agentModels.clear(); })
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
function agentList(name, chosen, pick, extra = [], close = "") {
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
  return element("div", { className: "card agents", role: "radiogroup", ariaLabel: "Agent" }, ...[...extra, ...view.harnesses].map(line), element("div", { className: "agent-acts" }, again, close));
}

// The bot whose list of agents the person opened.
let choosingAgent = "";

// One line for an agent that works. The full list shows when the person wants another one, or when the bot cannot answer.
// An old bot can have an agent that this list does not have. It stays on the list, so the choice is clear.
function harnessCard(assistant) {
  const known = view.harnesses.find((harness) => harness.id === assistant.harness);
  const isUsable = known && !["missing", "signed_out"].includes(known.status);
  const toLine = () => document.querySelector("[data-key=agent-change]")?.focus();
  if (isUsable && choosingAgent !== assistant.id) {
    const change = linkButton("Change…", () => { choosingAgent = assistant.id; redraw(); document.querySelector(`[data-key="agent-${assistant.harness}"]`)?.focus(); }, `Change the agent of ${assistant.name}`);
    change.dataset.key = "agent-change";
    const [text, tone] = AGENT_STATUS[known.status];
    return element("div", { className: "card agent-now" }, element("div", { className: "row" },
      element("span", { className: "agent-name", title: known.version ? `Version ${known.version}` : "" }, known.name), element("span", { className: tone }, text), change));
  }
  return agentList("agent", assistant.harness,
    (harness) => invoke("set_harness", { bot: assistant.id, harness })
      .then(() => { choosingAgent = ""; return refresh(); }).then(toLine)
      .catch((error) => { toast(String(error)); redraw(); }),
    known ? [] : [{ id: assistant.harness, name: assistant.harness_name, status: "", fix: "Choose an agent, so this bot can answer." }],
    isUsable ? linkButton("Cancel", () => { choosingAgent = ""; redraw(); toLine(); }, "Keep the agent") : "");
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
  const instructions = element("textarea", { rows: 2, disabled: true, placeholder: "What this bot must do and must not do" });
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

const COMMAND_RULE = "Shell: ";

function ruleText(tool) {
  const [kind, rest] = tool.split(/: (.*)/s);
  if (appRule(tool)) return appRule(tool);
  if (kind === "Shell" && rest) return `Run this command: ${rest}`;
  if (kind === "browser_open" && rest) return `Open ${rest} in its browser`;
  return kind === "WebFetch" && rest ? `Open pages of ${rest}` : AGENT_TOOLS[tool]?.[0] ?? tool;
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
  const remove = linkButton("Remove", () => changeRule("remove_rule", { id: rule.id }), `Remove the rule ${text}`);
  return element("div", { className: "rule", dataset: { key: `rule-${rule.id}` } }, element("span", { className: "rule-text", title: text }, ...(rule.tool.startsWith(COMMAND_RULE) ? ["Run ", element("code", {}, rule.tool.slice(COMMAND_RULE.length))] : [text])), level, remove);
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
  statusCard(assistant),
  workLinks(assistant)];

function wakeGroup(item, problem, fix) {
  const teach = element("button", { type: "button", className: "push", ariaLabel: `Teach the wake name of ${item.name}` }, item.has_word && !problem ? "Teach again…" : "Teach…");
  teach.addEventListener("click", () => openTeach(item, item.name));
  const taught = item.has_word && !problem;
  const line = row(`“${item.name}”`, taught, "Taught", problem ? fix : "Not taught");
  line.append(teach);
  return group("wake", "Wake name", taught, "",
    element("div", { className: "card wake" }, line),
    problem ? element("p", { className: "muted note" }, problem) : "");
}

// An urgent message is the only one that Crewdy can say in quiet hours, and only for a bot with this switch on.
function noticesGroup(assistant) {
  const breaks = element("input", { type: "checkbox", role: "switch", className: "switch", checked: assistant.breaks_quiet, dataset: { key: "breaks-quiet" } });
  breaks.addEventListener("change", () => runCommand("set_breaks_quiet", { bot: assistant.id, on: breaks.checked }));
  return group("notices", "Notices", true, assistant.breaks_quiet ? "Can break quiet hours" : "Keeps quiet hours",
    element("div", { className: "card" }, element("label", { className: "row" }, element("span", {}, "Urgent messages can break quiet hours"), breaks)));
}

function moreParts(assistant) {
  return [
    element("p", { className: "section" }, "Agent"),
    harnessCard(assistant),
    modelCard(assistant),
    filesGroup(assistant),
    appsGroup(assistant),
    rulesGroup(assistant),
    computerGroup(assistant),
    accessGroup(assistant),
    group("voice", "Voice", true, `${assistant.voice ?? "System voice"}, ${assistant.speed.toFixed(1)}x`, voiceCard(assistant)),
    noticesGroup(assistant),
    ideasGroup(assistant),
    wakeGroup(assistant, assistant.name_problem, "Rename the bot")];
}

// The open tasks and the pages of a bot or a chat.
const openTasks = (id) => (listOf("list_tasks", "") ?? []).filter((task) => task.state !== "resolved" && isFrom(id, task));
const pagesFrom = (id) => (listOf("list_pages", "") ?? []).filter((page) => isPageFrom(id, page));

function workLinks(assistant) {
  const link = (name, label, amount, run) => {
    const button = element("button", { type: "button", className: "push", ariaLabel: `${label} of ${assistant.name}`, dataset: { key: `work-${name}` } }, icon(name), label, element("span", { className: "muted" }, String(amount)));
    button.addEventListener("click", run);
    return button;
  };
  return element("div", { className: "work-links" },
    link("task", "Tasks", openTasks(assistant.id).length + view.approvals.filter((approval) => isFrom(assistant.id, approval)).length, () => openTaskList(assistant.id)),
    link("page", "Pages", pagesFrom(assistant.id).length, () => openLibrary(0, assistant.id)));
}

// The details of a group or a channel.
const WORK_SHOWN = 3;
const WAKE_NAME = /^[A-Za-z ]{2,20}$/;
const KIND_NAMES = { group: "Group", channel: "Channel" };

function lineButton(key, lead, name, hint, run) {
  const button = element("button", { type: "button", className: "line-button", dataset: { key } }, lead, element("span", { className: "label" }, name), element("span", { className: "muted" }, hint));
  button.addEventListener("click", run);
  return button;
}

function chatParts(chat) {
  const edit = element("button", { type: "button", className: "icon", title: "Edit", ariaLabel: `Edit ${chat.name}` });
  edit.innerHTML = PENCIL;
  edit.addEventListener("click", () => openChatSheet(chat));
  const work = (title, all, line, showAll, none) => [element("p", { className: "section" }, title),
    element("div", { className: "card lines" }, ...(all.length ? all.slice(0, WORK_SHOWN).map(line) : [element("p", { className: "muted" }, none)]),
      all.length > WORK_SHOWN ? linkButton(`Show all ${all.length}`, showAll, `Show all ${title.toLowerCase()}`) : "")];
  const kind = KIND_NAMES[chat.kind].toLowerCase();
  const act = (label, run, tone = "") => {
    const button = element("button", { type: "button", className: `push ${tone}`, dataset: { key: label } }, label);
    button.addEventListener("click", run);
    return button;
  };
  return [
    element("div", { className: "who" }, face(chat, "large"),
      element("div", { className: "name-line" }, element("h1", {}, chat.name), edit),
      element("p", { className: "muted" }, chat.archived ? `Archived ${kind}` : KIND_NAMES[chat.kind])),
    element("p", { className: "section" }, "Purpose"),
    element("div", { className: "card purpose" }, chat.purpose ? element("p", {}, chat.purpose) : element("p", { className: "muted" }, `Click Edit to say what this ${kind} is for`)),
    element("p", { className: "section" }, "Bots"),
    element("div", { className: "card lines" }, ...chat.bots.map(botOf).filter(Boolean).map((bot, index) =>
      lineButton(`member-${bot.id}`, avatar(bot, "small"), bot.name, index ? bot.role : ["Lead", bot.role].filter(Boolean).join(" · "), () => openPage(bot.id)))),
    ...work("Tasks", openTasks(chat.id), (task) => lineButton(`task-${task.id}`, icon("task"), task.title, TASK_STATES[task.state], () => openTaskList(chat.id)), () => openTaskList(chat.id), "No open tasks here"),
    ...work("Pages from these bots", pagesFrom(chat.id), (page) => lineButton(`page-${page.id}`, icon("page"), page.title, nameOf(page.bot), () => openLibrary(page.id)), () => openLibrary(0, chat.id), "No pages yet"),
    wakeGroup(chat, WAKE_NAME.test(chat.name) ? "" : `A wake name has 2 to 20 English letters and spaces. Click Edit to give this ${kind} another name.`, "Needs another name"),
    element("div", { className: "chat-acts" }, act("Edit…", () => openChatSheet(chat)),
      act(chat.archived ? "Bring back" : "Archive", () => archiveChat(chat, !chat.archived)), act("Delete…", () => confirmRemoveChat(chat), "danger-text"))];
}

const chatSignature = (chat) => JSON.stringify([chat, view.bots.map((bot) => [bot.id, bot.name, bot.role, bot.mascot, bot.avatar, Boolean(photoOf(bot))]),
  lists.get(listName("list_tasks", ""))?.json, lists.get(listName("list_pages", ""))?.json]);

async function archiveChat(chat, archived) {
  if (await runCommand("archive_chat", { chat: chat.id, archived })) toast(archived ? `${chat.name} is archived. A new message brings it back.` : `${chat.name} is back in the sidebar`);
}

async function confirmRemoveChat(chat) {
  const kind = KIND_NAMES[chat.kind].toLowerCase();
  const yes = await confirmSheet(`Delete ${chat.name}?`,
    `Crewdy deletes this ${kind}, its messages, and its wake name from this computer. The bots, their pages, and the activity log stay. You cannot undo this.`, "Delete");
  if (yes && await runCommand("remove_chat", { chat: chat.id })) { toast(`${chat.name} deleted`); promptBox().focus(); }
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

// Returns false when the core gives an error.
async function loadList(command, id, args) {
  const name = listName(command, id);
  const entry = lists.get(name) ?? { asked: 0, json: "", list: null };
  lists.set(name, entry);
  const asked = (entry.asked += 1);
  try {
    const list = await invoke(command, args);
    while (press) await press;
    const json = JSON.stringify(list);
    // An answer to an older question is of no use, and the same answer needs no redraw.
    if (asked !== entry.asked || json === entry.json) return true;
    Object.assign(entry, { json, list });
    redraw();
    if (command === "list_skills") drawSuggestions();
    return true;
  } catch (error) {
    toast(String(error));
    return false;
  }
}

const loadTasks = () => loadList("list_tasks", "", {});
const loadPages = () => loadList("list_pages", "", { bot: null });

// Loads again what the open screen or the open tab shows. The chat also shows the names of the routines.
async function loadTab() {
  if (!view) return;
  followApps();
  if (screen) return SCREENS[screen].load();
  const assistant = currentChat();
  if (!assistant) return;
  const bot = assistant.id;
  if (isChat(assistant) || detailsTab === "Profile") await Promise.all([loadTasks(), loadPages()]);
  if (isChat(assistant)) return;
  await Promise.all([
    detailsTab === "Profile" && loadFiles(bot),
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
  const tone = /^(Delete|Remove)/.test(label) ? "danger-text" : "";
  const button = element("button", { type: "button", className: `link-button ${tone}`, ariaLabel: name || null, dataset: { key: label.replace("…", "") } }, label);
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

// A bot's own chat has the ID of the bot. Each other source is a group or a channel.
function memoryFrom({ author, source }) {
  const name = botOf(source)?.name;
  const place = chatOf(source)?.name ?? "a deleted chat";
  return { you: "Added by you", bot: name ? `Saved by ${name}` : `Saved in ${place}`, learned: name ? `Learned in your chat with ${name}` : `Learned in ${place}` }[author];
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
  return element("div", { className: "card item proposal", role: "group", ariaLabel: `Can the bot remember this? ${memory.text}`, dataset: { key: `memory-${memory.id}` } },
    element("p", { className: "item-text" }, memory.text),
    element("p", { className: "muted" }, `For ${!memory.bot ? "all bots" : memory.bot === view.page ? "this bot only" : `${nameOf(memory.bot)} only`}`),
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
    element("div", { className: "item-acts" }, linkButton("Edit", edit, `Edit: ${memory.text}`), linkButton("Delete…", () => deleteMemory(memory), `Delete: ${memory.text}`)));
}

const memorySignature = (assistant) => JSON.stringify([lists.get(listName("list_memories", assistant.id))?.json, editing.id, isReadBack(lastTurn(assistant)), [...view.bots, ...view.chats].map((item) => item.name)]);

// The questions of a bot about new memories stand at the end of its chat.
function focusProposals() {
  const node = document.querySelector("#messages .proposals");
  node?.scrollIntoView({ block: "nearest" });
  (node?.querySelector(".default") ?? promptBox()).focus();
}

const emptyTab = (title, text, ...rest) => element("div", { className: "tab-empty" }, element("p", { className: "empty-name" }, title), element("p", {}, text), ...rest);

function memoryParts(assistant) {
  const list = listOf("list_memories", assistant.id);
  if (!list) return [element("p", { className: "tab-empty" }, "Loading…")];
  if (!list.length) return [emptyTab("No memories yet", "Add one above, or say “remember that…” in the chat.")];
  // In the order of the chat, the oldest first.
  const open = list.filter((memory) => !memory.confirmed).sort((one, two) => one.id - two.id);
  const known = list.filter((memory) => memory.confirmed);
  // The chat asks about its own ones, so here they are one line that goes there. The end of an interview asks about all of
  // them with one question, so then each one has its card here.
  const isAsked = (memory) => memory.source === assistant.id && !isReadBack(lastTurn(assistant));
  const asked = open.filter(isAsked).length;
  const goThere = lineButton("asked-in-chat", icon("note"), asked === 1 ? "1 memory waits for your approval" : `${asked} memories wait for your approval`, "In the chat", focusProposals);
  return [
    asked ? element("div", { className: "card lines" }, goThere) : "",
    ...(open.length > asked ? [element("p", { className: "section" }, `Can ${assistant.name} remember this?`), ...open.filter((memory) => !isAsked(memory)).map((memory) => proposalCard(memory, toNewMemory))] : []),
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
  const plan = { kind: "custom", time: "08:00", days: [1], date: 1, minute: 0, line, day: "" };
  if (!isNumber(minute) || month !== "*") return plan;
  if (hour === "*" && date === "*" && weekday === "*") return { ...plan, kind: "hour", minute: Number(minute) };
  if (!isNumber(hour)) return plan;
  plan.time = `${hour.padStart(2, "0")}:${minute.padStart(2, "0")}`;
  if (weekday === "*") return date === "*" ? { ...plan, kind: "day" } : isNumber(date) ? { ...plan, kind: "month", date: Number(date) } : plan;
  const days = date === "*" && cronDays(weekday);
  if (!days) return plan;
  return { ...plan, kind: days.join() === "1,2,3,4,5" ? "weekdays" : "days", days };
}

const two = (number) => String(number).padStart(2, "0");

// One time, at the date and the time that a routine has as "2027-01-02 09:30". A new one starts at the next full hour.
function oncePlan(at) {
  const next = new Date(Date.now() + 3_600_000);
  const [day, time] = at ? at.split(" ") : [`${next.getFullYear()}-${two(next.getMonth() + 1)}-${two(next.getDate())}`, `${two(next.getHours())}:00`];
  return { ...planOf(""), kind: "once", day, time };
}

const timeOf = (at) => new Date(at.trim().replace(" ", "T")).getTime();
// A bot can write a date that is none.
const atText = (at) => (Number.isNaN(timeOf(at)) ? at : timeLabel(timeOf(at) / 1000));
const onceText = (at) => `Once: ${atText(at)}`;
const isOnce = (routine) => Boolean(routine.at);
// Work with one date turns itself off when it runs.
const isOver = (routine) => isOnce(routine) && !routine.on && routine.next * 1000 <= Date.now();
// Why work with one date is over but not done, or an empty text. A deleted chat takes the runs with it, so then the time of
// the last run is all that is left.
function unfinished({ last, status }) {
  if (!last) return "Did not run";
  if (ENDED_BADLY.includes(status)) return "Did not finish";
  return isOpen({ status }) ? RUN_STATUS[status] : "";
}
const isDone = (routine) => isOver(routine) && !unfinished(routine);
const planFor = (routine) => (isOnce(routine) || kindOf(routine) === "reminder" ? oncePlan(routine.at) : planOf(routine.schedule));

function lineOf(plan) {
  const [hour, minute] = plan.time.split(":").map(Number);
  return {
    day: `${minute} ${hour} * * *`,
    weekdays: `${minute} ${hour} * * mon-fri`,
    days: `${minute} ${hour} * * ${plan.days.map((day) => CRON_DAYS[day]).join(",")}`,
    hour: `${plan.minute} * * * *`,
    month: `${minute} ${hour} ${plan.date} * *`,
    custom: plan.line.trim(),
    once: "",
  }[plan.kind];
}

function planText({ kind, time, days, date, minute, line, day: once }) {
  if (kind === "once") return onceText(`${once} ${time}`);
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
const RUN_STATUS = { queued: "Waits for its turn", working: "Working", waiting: "Needs your approval", paused: "Paused", done: "Done", failed: "Failed", interrupted: "Stopped", quiet: "Nothing to report" };

// A second try can repeat a step, so the person first sees the steps that ran.
async function retryTurn(name, chat, id) {
  let turn;
  try { turn = (await invoke("history_page", { chat, before: id + 1 })).at(-1); } catch (error) { return toast(String(error)); }
  if (turn?.id !== id) return toast("This run is not in the chat any more");
  if (await confirmSheet(`Run “${name}” again?`, ranText(turn), "Try again", "default")) await runCommand("retry", { turn: id });
}

function runItem(routine, run) {
  const bad = ENDED_BADLY.includes(run.status);
  const text = run.error || run.result;
  return element("li", { dataset: { key: `run-${run.turn}` } },
    element("div", { className: "item-head" }, element("p", {}, timeLabel(run.time)), element("span", { className: `run-status ${bad ? "no" : "muted"}` }, RUN_STATUS[run.status] ?? run.status)),
    run.note ? element("p", { className: "muted" }, run.note) : "",
    text ? element("p", { className: "clamp" }, text) : "",
    // The chat does not keep a run with nothing to report.
    run.status === "quiet" ? "" : element("div", { className: "item-acts" }, linkButton("Open in chat", () => openMessage(routine.bot, run.turn)), bad ? linkButton("Try again", () => retryTurn(routine.name, routine.bot, run.turn)) : ""));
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

// The label in the chat and on the card, and the text of a new one in the sheet.
const ROUTINE_KINDS = { routine: ["Routine", "Routine"], brief: ["Brief", "Morning brief"], tracker: ["Page tracker", "Page tracker"], reminder: ["Reminder", "Reminder"] };
const kindOf = (routine) => (ROUTINE_KINDS[routine.kind] ? routine.kind : "routine");
const LEVEL_NAMES = [["info", "Only in the chat"], ["notice", "Show a notice"], ["urgent", "Say it aloud"]];

// The core gives the words of the web tool, which most people cannot read.
const PAGE_PROBLEMS = [
  [/could not resolve/i, "Crewdy cannot find this web site. Check the address and your internet connection."],
  [/timed? ?out/i, "The web site took too long to answer."],
  [/failed to connect|couldn't connect|connection refused/i, "The web site does not answer."],
  [/certificate|ssl|tls/i, "The web site has a security problem, so Crewdy does not read it."],
  [/maximum file size/i, "This page is too large to read."],
  [/error 40[134]/i, "The page is not there, or it needs a sign-in."],
  [/error 5\d\d/i, "The web site has a problem of its own now."],
];
const problemText = (problem) => PAGE_PROBLEMS.find(([pattern]) => pattern.test(problem))?.[1] ?? problem;

async function deleteRoutine(routine) {
  const what = kindOf(routine) === "reminder" ? "Crewdy deletes the reminder." : "Crewdy deletes the routine and its run history.";
  if (!await confirmSheet(`Delete “${routine.name}”?`, `${what} The messages stay in the chat. You cannot undo this.`, "Delete")) return;
  if (await runCommand("delete_routine", { id: routine.id })) document.querySelector('[data-key="new-routine"]')?.focus();
}

function routineCard(routine) {
  const on = element("input", { type: "checkbox", role: "switch", className: "switch", checked: routine.on, ariaLabel: `Run ${routine.name}`, title: routine.on ? "Pause this routine" : "Turn this routine on", dataset: { key: "on" } });
  on.addEventListener("change", () => runCommand("save_routine", { routine: { ...routine, on: on.checked } }));
  const shown = openRuns === routine.id;
  const runs = linkButton("History", () => showRuns(shown ? 0 : routine.id), `Runs of ${routine.name}`);
  runs.ariaExpanded = String(shown);
  const start = async () => { if (await runCommand("run_routine", { id: routine.id })) await showRuns(routine.id); };
  const kind = kindOf(routine);
  const level = LEVEL_NAMES.find(([value]) => value === routine.level)?.[1];
  const over = isOver(routine);
  const reminds = kind === "reminder";
  return element("div", { className: `card item${routine.on ? "" : " is-off"}`, role: "group", ariaLabel: routine.name, dataset: { key: `routine-${routine.id}` } },
    element("div", { className: "item-head" }, element("p", { className: "item-text item-name" }, reminds ? routine.instruction : routine.name), over ? "" : on),
    routine.steps ? element("p", { className: "muted" }, "You taught this") : "",
    kind === "routine" || routine.name === ROUTINE_KINDS[kind][1] ? "" : element("p", { className: "muted" }, kind === "brief" ? ROUTINE_KINDS.brief[1] : [ROUTINE_KINDS[kind][0], level].filter(Boolean).join(" · ")),
    element("p", {}, reminds ? atText(routine.at) : isOnce(routine) ? onceText(routine.at) : scheduleText(routine.schedule)),
    over && unfinished(routine) ? element("p", { className: ENDED_BADLY.includes(routine.status) ? "problem" : "muted" }, unfinished(routine)) : "",
    isOnce(routine) && (over || routine.on) ? "" : element("p", { className: "muted" }, routine.on ? `Next ${kind === "tracker" ? "check" : "run"}: ${timeLabel(routine.next)}` : "Paused"),
    kind === "tracker" ? element("p", { className: "muted one-line", title: routine.url }, routine.url) : "",
    routine.instruction && !reminds ? element("p", { className: "muted clamp" }, routine.instruction) : "",
    routine.problem ? element("p", { className: "problem" }, icon("alert"), element("span", {}, `The last check failed. ${problemText(routine.problem)}`)) : "",
    element("div", { className: "item-acts" }, ...(reminds ? [] : [linkButton("Run now", start, `Run ${routine.name} now`), runs]),
      linkButton("Edit", () => openRoutine(routine), `Edit ${routine.name}`), linkButton("Delete…", () => deleteRoutine(routine), `Delete ${routine.name}`)),
    shown ? runList(routine) : "");
}

const routineSignature = (assistant) => JSON.stringify([lists.get(listName("list_routines", assistant.id))?.json, openRuns,
  lists.get(listName("routine_runs", openRuns))?.json, new Date().toDateString(), assistant.name]);

function routineParts(assistant) {
  const list = listOf("list_routines", assistant.id);
  const add = element("button", { type: "button", className: `push ${list?.length ? "" : "default"}`, dataset: { key: "new-routine" } }, "New routine…");
  const teach = element("button", { type: "button", className: "push", title: "Do a task once in its browser, and save it as a routine", dataset: { key: "teach-routine" } }, "Teach by doing…");
  teach.addEventListener("click", () => takeControl(assistant, { teaching: true }));
  add.addEventListener("click", () => openRoutine({ id: 0, bot: assistant.id, name: "", instruction: "", schedule: "0 8 * * mon-fri", on: true, kind: "routine", url: "", level: "notice", at: "", quiet: true }));
  if (!list) return [element("p", { className: "tab-empty" }, "Loading…")];
  const make = element("div", { className: "button-pair" }, add, teach);
  if (!list.length) return [emptyTab("No routines yet", `A routine is work that ${assistant.name} does on a schedule, such as a plan for your day at 8:00. You can also ask for one in the chat.`, make)];
  const over = list.filter(isDone);
  return [make, ...list.filter((routine) => !isDone(routine)).map(routineCard),
    ...(over.length ? [group("routines-done", "Done", true, String(over.length), ...over.map(routineCard))] : []), element("p", { className: "muted note" }, "Routines run only while this computer is awake and Crewdy is open.")];
}

// The sheet that makes or changes a routine.
const routineSheet = {
  dialog: document.getElementById("routine"),
  name: document.getElementById("routine-name"),
  instruction: document.getElementById("routine-instruction"),
  steps: document.getElementById("routine-steps"),
  when: document.getElementById("routine-when"),
  error: document.getElementById("routine-error"),
  url: document.getElementById("routine-url"),
  quiet: document.getElementById("routine-quiet"),
  level: document.getElementById("routine-level"),
  kind: "routine",
  routine: null,
  plan: null,
};
const PLAN_KINDS = [["once", "Once"], ["day", "Every day"], ["weekdays", "Weekdays"], ["days", "Days of the week"], ["hour", "Every hour"], ["month", "Every month"], ["custom", "Custom"]];

function planProblem({ kind, time, days, line, day }) {
  if (kind === "once" && !day) return "Choose a date";
  if (kind === "once" && time && timeOf(`${day} ${time}`) <= Date.now()) return "Choose a later time";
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
  // Only a plain routine has the choice between a schedule and one date.
  const kinds = PLAN_KINDS.filter(([value]) => routineSheet.kind === "routine" || value !== "once");
  const kind = routineSheet.kind === "reminder" ? "" : popup("How often", kinds, plan.kind, (value) => {
    // The custom line starts as the schedule that the person chose before.
    if (value === "custom") plan.line = lineOf(plan) || FIRST_SCHEDULE.routine;
    if (value === "once") Object.assign(plan, oncePlan());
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
    once: () => [planInput("day", { type: "date", ariaLabel: "Date", required: true, min: oncePlan().day }), time()],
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

// What the sheet says for each kind: the label and the example of the text, and the line above the buttons.
const ROUTINE_TEXTS = {
  routine: { label: "Instruction", example: "For example, Read my calendar and tell me what needs me today", note: "Routines run only while this computer is awake and Crewdy is open." },
  brief: { label: "Anything to add (optional)", example: "For example, Start with my first meeting", note: "One brief a day, when you are at the computer after this time. It says what needs you and what can wait, and Crewdy reads the start of it aloud." },
  tracker: { label: "What to look for", example: "For example, The price is under $300", note: "Crewdy reads the page, and the bot tells you only when there is something new. It can read public pages only, every 5 minutes or less often." },
  reminder: { label: "What to remind you about", example: "For example, Call Sam about Friday", note: "When the computer is asleep at this time, the reminder comes right after." },
};
const TAUGHT_NOTE = "The bot follows your steps, and still asks before it sends, buys, or deletes something. After the first run it asks you to check the result.";
const FIRST_SCHEDULE = { routine: "0 8 * * mon-fri", brief: "0 8 * * mon-fri", tracker: "0 * * * *" };

function drawRoutineKind() {
  const { kind } = routineSheet;
  const { label, example, note } = ROUTINE_TEXTS[kind];
  document.getElementById("routine-instruction-label").textContent = label;
  routineSheet.instruction.placeholder = example;
  routineSheet.instruction.rows = kind === "routine" ? 4 : 2;
  routineSheet.name.placeholder = kind === "tracker" ? "For example, Flight price" : "For example, Morning plan";
  document.getElementById("routine-note").textContent = routineSheet.routine.steps ? TAUGHT_NOTE : note;
  for (const node of routineSheet.dialog.querySelectorAll("[data-kind]")) node.hidden = !node.dataset.kind.split(" ").includes(kind);
  document.getElementById("routine-steps-field").hidden = !routineSheet.routine.steps;
}

// The kind of a saved routine does not change, and only a plain routine has steps, so only a new one has the choice.
function drawKindChoice() {
  const box = document.getElementById("routine-kind");
  box.parentElement.hidden = Boolean(routineSheet.routine.id || routineSheet.routine.steps);
  box.replaceChildren(popup("Kind", Object.entries(ROUTINE_KINDS).map(([value, [, text]]) => [value, text]), routineSheet.kind, (value) => {
    // A name and a schedule that Crewdy filled in follow the kind. What the person typed stays.
    const first = routineSheet.plan.kind === "once" || lineOf(routineSheet.plan) === FIRST_SCHEDULE[routineSheet.kind];
    if (first || value === "reminder") routineSheet.plan = value === "reminder" ? oncePlan() : planOf(FIRST_SCHEDULE[value]);
    if (["", ROUTINE_KINDS.brief[1]].includes(routineSheet.name.value)) routineSheet.name.value = value === "brief" ? ROUTINE_KINDS.brief[1] : "";
    routineSheet.kind = value;
    drawRoutineKind();
    drawWhen();
  }));
}

function openRoutine(routine) {
  const kind = kindOf(routine);
  Object.assign(routineSheet, { routine, kind, plan: planFor(routine) });
  document.getElementById("routine-title").textContent = routine.id ? `Edit ${ROUTINE_KINDS[kind][1].toLowerCase()}` : `New routine for ${nameOf(routine.bot)}`;
  routineSheet.name.value = routine.name;
  routineSheet.instruction.value = routine.instruction;
  routineSheet.steps.value = routine.steps ?? "";
  routineSheet.url.value = routine.url ?? "";
  routineSheet.quiet.checked = routine.quiet;
  routineSheet.level.replaceChildren(popup("How to tell you", LEVEL_NAMES, routine.level || "notice", () => {}));
  drawKindChoice();
  drawRoutineKind();
  routineError("");
  drawWhen();
  routineSheet.dialog.showModal();
  (kind === "reminder" ? routineSheet.instruction : routineSheet.name).focus();
}

// People leave out the start of an address, as in a browser.
const webAddress = (text) => (/^[a-z]+:\/\//i.test(text.trim()) ? text.trim() : `https://${text.trim()}`);

document.getElementById("routine-form").addEventListener("input", () => routineError(""));
document.getElementById("routine-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const { name, instruction, steps, url, level, quiet, kind, plan, routine } = routineSheet;
  const needed = { routine: [[name, "Type a name"], [instruction, "Type what the bot must do"]], brief: [[name, "Type a name"]],
    tracker: [[name, "Type a name"], [url, "Type the address of the page"], [instruction, "Type what to look for"]], reminder: [[instruction, "Type what to remind you about"]] }[kind];
  const [empty, missing] = needed.find(([box]) => !box.value.trim()) ?? [];
  const problem = missing ?? planProblem(plan);
  if (problem) { empty?.focus(); return routineError(problem); }
  const more = { ...(kind === "tracker" ? { url: webAddress(url.value) } : {}), ...(["tracker", "reminder"].includes(kind) ? { level: level.querySelector("select").value } : {}) };
  // A new date for work that is over means that it must run again.
  const once = plan.kind === "once" ? { at: `${plan.day} ${plan.time}`, on: routine.on || isOver(routine) } : { at: "" };
  try {
    await invoke("save_routine", { routine: { ...routine, name: name.value.trim(), instruction: instruction.value.trim(), steps: steps.value.trim(), schedule: lineOf(plan), kind, quiet: quiet.checked, ...once, ...more } });
  } catch (error) {
    return routineError(String(error));
  }
  routineSheet.dialog.close();
  await loadTab();
});
// Nobody else has the steps of a new task, so a lost sheet would mean that the person does it all again.
async function closeRoutine() {
  const { dialog, routine, steps } = routineSheet;
  if (!routine.id && steps.value.trim() && !await confirmSheet("Throw away this task?", "The steps that you showed are not saved. You cannot undo this.", "Throw away")) return;
  dialog.close();
}
document.getElementById("routine-cancel").addEventListener("click", closeRoutine);
routineSheet.dialog.addEventListener("cancel", (event) => { event.preventDefault(); closeRoutine(); });

// The panel has regions, so a redraw touches only the parts that can change and never the text that the person edits.
let detailsKey = "";
const DETAIL_REGIONS = {
  Profile: (assistant, region) => [region("head"), profileEditor(assistant), region("more")],
  Memories: (assistant, region) => [memoryForm(assistant), region("list")],
  Routines: (assistant, region) => [region("list")],
  Activity: (assistant, region) => [region("list")],
};

// The boxes of these parts keep their nodes while nothing in them changed, so a redraw does not take a text from the person.
function drawChanged(box, signature, parts) {
  if (drawn.get(box) === signature) return;
  drawn.set(box, signature);
  keepFocus(box, () => box.replaceChildren(...parts()));
}

function renderDetails(assistant) {
  const profile = document.getElementById("profile");
  const key = isChat(assistant) ? assistant.id : `${detailsTab}|${assistant.id}`;
  const region = (name) => element("div", { className: "region", dataset: { region: name } });
  if (isChat(assistant)) {
    if (key !== detailsKey) {
      detailsKey = key;
      profile.replaceChildren(region("chat"));
      loadTab();
    }
    return drawChanged(profile.firstElementChild, chatSignature(assistant), () => chatParts(assistant));
  }
  if (key !== detailsKey) {
    detailsKey = key;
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
  const [parts, signature] = { Memories: [memoryParts, memorySignature], Routines: [routineParts, routineSignature] }[detailsTab];
  drawChanged(profile.querySelector('[data-region="list"]'), signature(assistant), () => parts(assistant));
}
const drawn = new WeakMap();

// The sheet that makes or changes a group or a channel.
const chatSheet = {
  dialog: document.getElementById("chat-sheet"),
  name: document.getElementById("chat-name"),
  icon: document.getElementById("chat-icon"),
  purpose: document.getElementById("chat-purpose"),
  bots: document.getElementById("chat-bots"),
  lead: document.getElementById("chat-lead"),
  error: document.getElementById("chat-error"),
  chat: null,
  // The IDs of the chosen bots, the lead bot first.
  chosen: [],
};
const CHAT_ICONS = ["💼", "✈️", "🏠", "📚", "🎨", "🛒", "🧾", "❤️"];
const EMOJI = /\p{Extended_Pictographic}|\p{Regional_Indicator}|\u20E3/u;
const CHAT_TEXTS = {
  group: ["New group", "Two or more bots share one chat. Say the name of the group to talk to it.", "For example, Plan the summer trip"],
  channel: ["New channel", "One place for one piece of work, with one bot or more.", "For example, Get the tax forms ready"],
};

function chatError(text) {
  chatSheet.error.textContent = text;
  chatSheet.error.hidden = !text;
}

function drawChatBots() {
  const { chosen } = chatSheet;
  keepFocus(chatSheet.bots, () => chatSheet.bots.replaceChildren(...view.bots.map((bot) => {
    const input = element("input", { type: "checkbox", checked: chosen.includes(bot.id), dataset: { key: `in-${bot.id}` } });
    input.addEventListener("change", () => {
      chatSheet.chosen = input.checked ? [...chosen, bot.id] : chosen.filter((id) => id !== bot.id);
      drawChatBots();
    });
    return element("label", { className: "pick" }, input, avatar(bot, "small"), element("span", { className: "label" }, bot.name), element("span", { className: "muted" }, bot.role));
  })));
  chatSheet.lead.parentElement.hidden = chosen.length < 2;
  chatSheet.lead.replaceChildren(popup("Lead bot", chosen.map((id) => [id, nameOf(id)]), chosen[0], (id) => { chatSheet.chosen = [id, ...chatSheet.chosen.filter((other) => other !== id)]; }));
}

function openChatSheet(chat) {
  Object.assign(chatSheet, { chat, chosen: chat.bots.filter(botOf) });
  const [title, about, example] = CHAT_TEXTS[chat.kind];
  document.getElementById("chat-title").textContent = chat.id ? `Edit ${chat.name}` : title;
  document.getElementById("chat-about").textContent = chat.id && chat.has_word ? "With a new name, teach the wake name again." : about;
  document.getElementById("chat-submit").textContent = chat.id ? "Save" : "Create";
  chatSheet.name.value = chat.name;
  chatSheet.icon.value = chat.icon;
  chatSheet.purpose.value = chat.purpose;
  chatSheet.purpose.placeholder = example;
  chatError("");
  drawChatBots();
  chatSheet.dialog.showModal();
  chatSheet.name.focus();
}

const newChat = (kind) => () => openChatSheet({ id: "", kind, name: "", icon: "", purpose: "", bots: kind === "channel" && botOf(view.page) ? [view.page] : [] });

document.getElementById("chat-icons").append(...CHAT_ICONS.map((emoji) => {
  const button = element("button", { type: "button", className: "idea", ariaLabel: `Icon ${emoji}` }, emoji);
  button.addEventListener("click", () => { chatSheet.icon.value = emoji; chatError(""); });
  return button;
}));

document.getElementById("chat-form").addEventListener("input", () => chatError(""));
document.getElementById("chat-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const { chat, chosen, name, icon, purpose } = chatSheet;
  const symbol = icon.value.trim();
  const letters = [...new Intl.Segmenter().segment(symbol)].length;
  const [box, problem] = !name.value.trim() ? [name, "Type a name"] : symbol && (letters > 1 || !EMOJI.test(symbol)) ? [icon, "Use one emoji for the icon"]
    : chat.kind === "group" && chosen.length < 2 ? [chatSheet.bots.querySelector("input:not(:checked)") ?? name, view.bots.length < 2 ? "A group needs two bots. Add another bot first." : "Choose two bots or more"]
    : !chosen.length ? [chatSheet.bots.querySelector("input") ?? name, "Choose one bot or more"] : [];
  if (problem) { box.focus(); return chatError(problem); }
  let id;
  try {
    id = await invoke("save_chat", { chat: { ...chat, name: name.value.trim(), icon: symbol, purpose: purpose.value.trim(), bots: chosen } });
  } catch (error) {
    return chatError(String(error));
  }
  chatSheet.dialog.close();
  await refresh();
  await openPage(id);
  if (!chat.id) promptBox().focus();
});
document.getElementById("chat-cancel").addEventListener("click", () => chatSheet.dialog.close());

// Teach wake name: the shown name is the wake word, so Crewdy hears it 5 times before it is saved.
const sheet = {
  dialog: document.getElementById("teach"),
  assistant: null,
  name: "",
  // The sentence to read, in place of a name.
  sentence: "",
  running: false,
};

function drawTakes(current) {
  document.getElementById("teach-takes").replaceChildren(...Array.from({ length: sheet.sentence ? 1 : TAKES }, (_, index) => {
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
  Object.assign(sheet, { assistant, name, sentence: "", running: false });
  const say = `Say “${name}” after each tone, 5 times, in your normal voice.`;
  // The name is also the wake word, so a rename saves only after the 5 takes.
  const [title, text] = name.toLowerCase() === assistant.name.toLowerCase()
    ? [`Teach “${name}”`, `${say} Crewdy then wakes ${name} when it hears the name.`]
    : [`Rename to “${name}”`, `${say} Crewdy uses the new name after the 5 takes. Until then, the name stays “${assistant.name}”.`];
  showTeach(title, text, "Cancel");
}

// One sentence for the voice print of the person. It comes after the takes of a name, or from the Setup checklist.
function openSentence(taught = "") {
  Object.assign(sheet, { sentence: view.sentence, running: false });
  const before = taught ? `Crewdy now wakes ${taught} when you say “${taught}”. ` : "";
  showTeach("Read one sentence", `${before}Read this aloud after the tone, in your normal voice. It helps Crewdy tell your voice from others. You do it once for all bots.`, taught ? "Skip" : "Cancel");
}

function showTeach(title, text, leave) {
  document.getElementById("teach-title").textContent = title;
  document.getElementById("teach-text").textContent = text;
  document.getElementById("teach-cancel").textContent = leave;
  Object.assign(document.getElementById("teach-sentence"), { textContent: sheet.sentence, hidden: !sheet.sentence });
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
    const name = sheet.sentence ? await invoke("record_sentence", {}) : await invoke("teach_wake_name", { bot: sheet.assistant.id, name: sheet.name });
    drawTakes(TAKES + 1);
    sheetStatus(name ? `Crewdy now wakes ${name} when you say “${name}”` : "Crewdy knows your voice better now", "ok");
    start.textContent = "Done";
    await refresh();
    if (name && view.sentence && !view.sentence_read && sheet.dialog.open) openSentence(name);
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
  if (sheet.sentence) sheetStatus(payload > 1 ? "Checking…" : "Read it aloud now");
  else sheetStatus(payload > TAKES ? "Checking the takes…" : `Say “${sheet.name}” now, ${payload} of ${TAKES}`);
});

async function closeTeach() {
  if (sheet.running) await invoke("stop_teaching");
  sheet.dialog.close();
}

// The bot name at the top of the chat opens its details, as the contact name does in Messages.
document.getElementById("title").addEventListener("click", () => { if (QUICK) chooseChat(); else setCollapsed("details", false); });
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
    element("div", { className: "editor-buttons" }, editorButton("Cancel", closeEditor), editorButton("Set avatar", store, true))];
}

function uploadBody() {
  if (!editor.photo) {
    return [element("div", { className: "drop" }, element("p", { className: "muted" }, "PNG, JPEG, GIF, or WebP"),
      editorButton("Choose image…", chooseFile, true))];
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
      editorButton("Set avatar", () => saveAvatar("set_avatar", { png: photoPng().toDataURL("image/png").split(",")[1] }), true))];
}

function renderEditor() {
  const reset = editor.assistant.avatar ? linkButton("Remove photo", async () => { await removeAvatar(editor.assistant); closeEditor(); }) : "";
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
  // As wide as the cards below it, so no part of a label shows at its side.
  editor.node.style.width = `${document.getElementById("profile").clientWidth - 32}px`;
  const width = editor.node.offsetWidth;
  editor.node.style.left = `${Math.min(window.innerWidth - width - 8, Math.max(8, box.left + box.width / 2 - width / 2))}px`;
  // A short window keeps the whole editor on screen, even if it covers the avatar.
  editor.node.style.top = `${Math.max(8, Math.min(box.bottom + 16, window.innerHeight - editor.node.offsetHeight - 8))}px`;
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
  aside: "M5 5h14v10H11l-4 4v-4H5z",
  asides: "M12 7.5V12l3 2M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16",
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
  import: "M14 5h4a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1h-4M4 12h10m0 0-4-4m4 4-4 4",
  trash: "M5 7h14M10 7V5h4v2M7 7l1 12h8l1-12",
  archive: "M4 5h16v4H4zM6 9v10h12V9M10 13h4",
  bot: "M6 9h12v10H6zM12 5v4M9.5 14h.01M14.5 14h.01",
  group: "M9 11a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM3.5 19a5.5 5.5 0 0 1 11 0M16 5.2a3 3 0 0 1 0 5.6M17.5 14a5.5 5.5 0 0 1 3 5",
  channel: "M9.5 4.5 7.5 19.5M16.5 4.5l-2 15M5 9.5h15M4 14.5h15",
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
const rowMenu = (event, item) => (isChat(item) ? groupMenu(event, item) : botMenu(event, item));

// A right-click on a group or a channel.
function groupMenu(event, chat) {
  event.preventDefault();
  hideHoverCard();
  showMenu(event.clientX, event.clientY, [
    [["name", "Edit…", () => openChatSheet(chat)],
      WAKE_NAME.test(chat.name) ? ["wake", "Teach wake name…", () => openTeach(chat, chat.name)] : null],
    [chat.archived ? ["show", "Bring back", () => archiveChat(chat, false)] : ["archive", "Archive", () => archiveChat(chat, true)],
      ["trash", "Delete…", () => confirmRemoveChat(chat), "danger"]],
  ]);
}

// The plus button of the sidebar. A group needs a bot first, so with no bots it adds one.
function addMenu(button) {
  if (!view?.bots.length) return openAddBot();
  const box = button.getBoundingClientRect();
  showMenu(box.left, box.bottom + 6, [[["bot", "New bot…", () => openAddBot()], ["group", "New group…", newChat("group")], ["channel", "New channel…", newChat("channel")]], [["import", "Import a bot…", openImport]]]);
}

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
      assistant.primary ? null : ["star", "Make primary bot", call("set_primary")],
      assistant.unread
        ? ["read", "Mark as read", call("set_unread", { unread: false })]
        : ["unread", "Mark as unread", call("set_unread", { unread: true })],
    ],
    [["copy", "Copy bot ID", () => copyText(assistant.id).then((copied) => copied && toast("Bot ID copied"))]],
    [
      ["name", "Rename…", onPage(() => startRename(assistant))],
      ["image", "Set avatar…", onPage(() => openEditor(assistant))],
      ["wake", "Teach wake name…", onPage(() => openTeach(assistant, assistant.name))],
      assistant.avatar ? ["image", "Remove photo", () => removeAvatar(assistant)] : null,
    ],
    [
      assistant.hidden
        ? ["show", "Show in sidebar", call("set_hidden", { hidden: false })]
        : ["hide", "Hide from sidebar", call("set_hidden", { hidden: true })],
      assistant.primary
        ? ["swap", "Replace with different bot", () => choosePrimary(assistant)]
        : ["trash", "Delete…", () => confirmDelete(assistant), "danger"],
    ],
  ]);
}

// The menu of the open chat, from the three-dot button beside Share.
function chatMenu(button, assistant) {
  const box = button.getBoundingClientRect();
  const empty = !historyOf(assistant).length;
  showMenu(box.right, box.bottom + 6, [
    [["copy", "Copy as text", () => copyChat(assistant), "", empty], ["export", "Export chat", () => exportChat(assistant), "", empty], isChat(assistant) ? ["name", "Edit…", () => openChatSheet(assistant)] : null],
    [["aside", "Ask on the side", () => openAside(assistant.id)], ["asides", "Past side chats", () => openAside(assistant.id, { old: true })]],
    [["trash", isChat(assistant) ? "Delete messages…" : "Delete chat…", () => confirmDeleteChat(assistant), "danger", empty]],
  ], true);
}

async function copyChat(assistant) {
  try { await invoke("copy_chat", { bot: assistant.id }); toast("Chat copied as text"); } catch (error) { toast(String(error)); }
}

async function exportChat(assistant) {
  try { toast(`Chat saved to ${await invoke("export_chat", { bot: assistant.id })}`, TOAST_PATH_MS); } catch (error) { toast(String(error)); }
}

async function confirmDeleteChat(assistant) {
  const [title, ok] = isChat(assistant) ? [`Delete all messages in ${assistant.name}?`, "Delete messages"] : [`Delete the chat with ${assistant.name}?`, "Delete chat"];
  const yes = await confirmSheet(title,
    `Crewdy deletes every message of this chat and its side chats from this computer. ${assistant.name} and the activity log stay. You cannot undo this.`, ok);
  if (!yes) return;
  try {
    await invoke("delete_chat", { bot: assistant.id });
    toast(isChat(assistant) ? "Messages deleted" : "Chat deleted");
    await refresh();
  } catch (error) {
    toast(String(error));
  }
}

// Each item is [icon, label, action, class, disabled]. A line separates the groups. x is the left edge, or the right one.
function showMenu(x, y, groups, fromRight = false) {
  const run = (action) => async () => { closeBotMenu(); await action(); };
  const nodes = [];
  botMenuNode.opener = document.activeElement;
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
  if (event.key === "Escape") { event.stopPropagation(); closeBotMenu(); botMenuNode.opener?.focus(); }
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
    `Crewdy removes ${assistant.name}, its wake name, avatar, chat, tasks, routines, and own memories from this computer. Its pages stay. You cannot undo this.`, "Delete");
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

// A click counts only when the mouse goes up on the node where it went down. So a redraw from new data waits for the end of
// a press, and at most for PRESS_MS, because a drag of a scroll bar can end with no event.
const PRESS_MS = 1000;
let press = null;
let resume = null;
let pressTimer = 0;
function endPress() {
  clearTimeout(pressTimer);
  // What waited goes on after the work of the click.
  if (resume) setTimeout(resume);
  press = resume = null;
}
document.addEventListener("pointerdown", () => {
  endPress();
  press = new Promise((resolve) => { resume = resolve; });
  pressTimer = setTimeout(endPress, PRESS_MS);
}, true);
// The browser knows the node of the click by now, so what the click starts can draw at once.
document.addEventListener("click", endPress, true);
// A press with no click, as at the end of a drag.
for (const end of ["pointerup", "pointercancel"]) document.addEventListener(end, () => setTimeout(endPress), true);

async function readView() {
  const before = view?.page;
  const now = await invoke("view");
  if (press) return press.then(readView);
  view = now;
  // A wake name or a new bot opens its chat over Tasks and Pages.
  if (before !== undefined && view.page !== before) screen = "";
  mergeLog();
  for (const turns of Object.values(view.history)) for (const turn of turns) if (!isOpen(turn)) live.delete(turn.id);
  follow(screen || view.page);
  takePicture();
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

const NO_MODELS = "Crewdy hears no wake names without the speech models. Click to open the Setup checklist.";

function renderListenPill() {
  const pill = document.getElementById("listen-toggle");
  pill.ariaPressed = String(view.listening && view.models);
  pill.querySelector(".label").textContent = !view.models ? "Set up speech" : view.listening ? "Listening" : "Paused";
  pill.title = !view.models ? NO_MODELS
    : view.listening
    ? "Crewdy listens for wake names. Click to pause and turn the microphone off."
    : "Wake names are paused and the microphone is off. Click to listen again.";
  pill.ariaLabel = pill.title;
}

function redraw() {
  renderListenPill();
  renderTalk();
  renderFetch();
  renderApps();
  const assistant = currentChat();
  renderSidebar();
  renderNeedsBar();
  renderAway();
  renderLogins();
  renderCrash();
  // With no bot open, the page shows the welcome, and the details panel has nothing to show.
  document.body.classList.toggle("no-bot", !assistant || screen !== "");
  document.body.classList.toggle("on-screen", screen !== "");
  screenBox.hidden = !screen;
  renderAside(assistant);
  applyWidth("details");
  // The chat has no size under a screen, so it waits until the person comes back.
  if (screen) return SCREENS[screen].render(screenBox);
  if (!assistant) return renderWelcome();
  renderChat(assistant);
  // A rename in progress keeps its text box until the person ends it.
  if (!document.querySelector(".rename-box")) renderDetails(assistant);
}

// Tasks or Pages in the place of the chat, or empty. The core does not know these two, so Back and Forward hold their names
// next to the IDs of bots and chats.
let screen = "";

// The wake word can change the page too, so the history follows each page change that refresh sees.
const history = { back: [], forward: [], current: null, moving: false };

function renderHistory() {
  document.getElementById("back").disabled = history.back.length === 0;
  document.getElementById("forward").disabled = history.forward.length === 0;
}

async function showPage(page) {
  if (Object.hasOwn(SCREENS, page)) {
    screen = page;
    // No chat is in view now, so a new reply counts as unread.
    await invoke("open_page", { bot: null });
    follow(page);
    redraw();
    if (!document.activeElement?.closest("#places")) toScreenHead();
    return SCREENS[page].load();
  }
  const covered = screen !== "";
  const inside = screenBox.contains(document.activeElement);
  screen = "";
  await invoke("open_page", { bot: page });
  await refresh();
  if (!covered) return;
  redraw();
  const box = document.getElementById("messages");
  if (stickToEnd) box.scrollTop = box.scrollHeight;
  if (inside) promptBox().focus();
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
  if (!isCollapsed(name) || (name === "details" && asideOpen())) return panel.width;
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
  else topbar.setProperty("--detail", (isCollapsed("details") && !asideOpen()) || document.body.classList.contains("details-auto") || document.body.classList.contains("no-bot") ? "0px" : `${width}px`);
}

// Under this window width the details panel steps aside, so the chat keeps room to read. The saved choice stays.
const DETAILS_AUTO_HIDE = 1000;

function applyWidths() {
  document.body.classList.toggle("details-auto", window.innerWidth < DETAILS_AUTO_HIDE);
  applyWidth("sidebar");
  applyWidth("details");
}

function setCollapsed(name, collapsed) {
  // The side chat has the place of the details.
  if (name === "details" && asideOpen()) closeAside();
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
  const item = sidebarItems()[index];
  if (item) openPage(item.id);
}

// The same commands come from the macOS menu bar, the keyboard, and the top bar.
const COMMANDS = {
  back: goBack,
  forward: goForward,
  "toggle-sidebar": () => setCollapsed("sidebar", !isCollapsed("sidebar")),
  "toggle-details": () => setCollapsed("details", !asideOpen() && !isCollapsed("details")),
  setup: openSetup,
  usage: () => openSettings("Usage"),
  away: () => setAway(!view.away),
  hush: () => invoke("stop_speaking").then(refresh).catch((error) => toast(String(error))),
  quit: () => invoke("quit_app"),
  "add-bot": () => openAddBot(),
  "new-group": () => newChat("group")(),
  "new-channel": () => newChat("channel")(),
  tasks: () => openTaskList(),
  pages: () => openLibrary(),
  apps: () => openApps(),
  settings: () => openSettings(),
  help: () => invoke("open_link", { name: "help" }).catch((error) => toast(String(error))),
  import: () => openImport(),
  feedback: () => openReport(),
  shortcuts: openShortcuts,
  about: openAbout,
  "prev-bot": () => stepBot(-1),
  "next-bot": () => stepBot(1),
  "toggle-listening": toggleListening,
  "zoom-in": () => stepZoom(1),
  "zoom-out": () => stepZoom(-1),
  "zoom-reset": () => setZoom(1),
  fullscreen: toggleFullscreen,
  palette: () => (QUICK ? chooseChat() : openPalette()),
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

// Add bot: a name, which is also the wake word, and an agent. Then Teach wake name opens for the new bot.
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

// Settings, in the sections that the Claude, Codex, and Grok desktop apps use and that apply to Crewdy.
// Each other file adds its panes as { name: { body, load } }. load is optional, and runs when the pane opens.
const PANES = { ...APPS_PANES, ...SETUP_PANES, ...IDEAS_PANES, ...PHONE_PANES, ...DESK_PANES };
// In groups: the app, its voice, what the bots can use, what they may do, and other places.
const SECTIONS = [["General", "Appearance", "Desktop", "Phone"], ["Voice", "Listening", "Notices"], ["Skills", "Apps", "Your setup", "Outside agents", "Usage"], ["Access", "Approvals", "Rules", "Activity log", "Privacy"]];
const settingsSheet = { dialog: document.getElementById("settings"), section: "General", values: null };

function toggle(label, key, hint = "") {
  const input = element("input", { type: "checkbox", className: "switch", checked: settingsSheet.values[key], role: "switch" });
  input.addEventListener("change", () => saveSettings({ [key]: input.checked }));
  return element("label", { className: "setting" },
    element("span", { className: "text" }, element("p", {}, label), hint ? element("p", { className: "muted" }, hint) : ""), input);
}

function setting(label, control, hint = "") {
  return element("div", { className: "setting" },
    element("span", { className: "text" }, element("p", {}, label), hint ? element("p", { className: "muted" }, ...[hint].flat()) : ""), control);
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
    toggle("Listen for wake names", "listening", "When this is off, Crewdy does not use the microphone."),
    toggle("Play the wake sound", "wake_sound", "A short tone when Crewdy hears a wake name."),
    ...talkSettings(),
  ],
  Notices: () => noticesSection(),
  Skills: () => skillsSection(),
  Rules: () => rulesSection(),
  "Activity log": () => logSection(),
  Privacy: () => [
    setting("Your words", "", "Crewdy listens on this computer. Only the text of a prompt goes to the agent of your bot, and to the company that runs that agent."),
    toggle("Learn about you", "learn_memories", "Crewdy saves facts from your own messages only, and shows them in Memories. This uses a little of your agent's plan."),
    setting("Keep chats", daysPopup("Keep chats", "history_days", [0, 30, 90, 365]), "Crewdy deletes older messages by itself."),
    setting("Chats", clearButton(), "All messages with all bots. The activity log stays."),
    toggle("Ask to report an error", "bug_reports", "When Crewdy stops with an error, it asks you the next time. You see the whole report before it goes anywhere."),
    setting("Privacy policy", action("Open", () => invoke("open_link", { name: "privacy" }))),
  ],
};

const FIRST_QUIET = { quiet_from: "22:00", quiet_to: "07:00" };
const SPOKEN_CHOICES = [0, 1, 3, 6, 12, 20];

function noticesSection() {
  const values = settingsSheet.values;
  const on = values.quiet_from !== "";
  const quiet = element("input", { type: "checkbox", role: "switch", className: "switch", checked: on });
  quiet.addEventListener("change", () => saveSettings(quiet.checked ? FIRST_QUIET : { quiet_from: "", quiet_to: "" }));
  // Each typed digit is a change. A new box at each one would take the caret back to the hour, so the boxes stay.
  const time = (key, label) => {
    const input = element("input", { type: "time", value: values[key], ariaLabel: label, required: true });
    input.addEventListener("change", async () => {
      if (!input.value) return;
      await saveSettings({ [key]: input.value }, false);
      if (settingsSheet.values.quiet_from === settingsSheet.values.quiet_to) settingsStatus("Choose two different times", "no");
    });
    return input;
  };
  const spoken = [...new Set([...SPOKEN_CHOICES, values.spoken_per_hour])].sort((a, b) => a - b).map((value) => [String(value), value ? String(value) : "None"]);
  return [
    element("label", { className: "setting" }, element("span", { className: "text" }, element("p", {}, "Quiet hours"),
      element("p", { className: "muted" }, "Your bots make no sound in this time. Urgent messages still show on screen.")), quiet),
    on ? setting("Hours", element("div", { className: "times" }, time("quiet_from", "Quiet hours start"), element("span", { className: "muted" }, "to"), time("quiet_to", "Quiet hours end")),
      "A bot can break quiet hours when you allow it in its details.") : "",
    setting("Spoken messages an hour", popup("Spoken messages an hour", spoken, String(values.spoken_per_hour), (value) => saveSettings({ spoken_per_hour: Number(value) })),
      "The most messages that your bots say aloud before you ask. The rest show on screen."),
  ];
}

// Skills: instructions that the person runs by name. Each one is a file, so the list loads again each time it shows.
const loadSkills = () => loadList("list_skills", "", {}).then(() => { if (settingsSheet.section === "Skills") renderSettings(); });
const botsOf = (skill) => (skill.bots.length ? skill.bots.filter(botOf).map(nameOf).join(", ") || "No bot" : "All bots");

function skillRow(skill) {
  if (skill.source) return sourcedSkill(skill);
  const on = element("input", { type: "checkbox", role: "switch", className: "switch", checked: skill.on, ariaLabel: `Turn on ${skill.name}`, dataset: { key: "on" } });
  on.addEventListener("change", async () => {
    try { await invoke("save_skill", { skill: { ...skill, on: on.checked } }); settingsStatus(""); } catch (error) { settingsStatus(String(error), "no"); }
    await loadSkills();
  });
  return element("div", { className: `skill${skill.on ? "" : " is-off"}`, dataset: { key: `skill-${skill.name}` } },
    element("div", { className: "item-head" }, element("p", { className: "item-name" }, `/${skill.name}`), on),
    skill.description ? element("p", {}, skill.description) : "",
    element("p", { className: "muted" }, skill.on ? botsOf(skill) : "Off, so no bot can run it"),
    element("div", { className: "item-acts" }, linkButton("Edit", () => openSkill(skill), `Edit ${skill.name}`), linkButton("Delete…", () => deleteSkill(skill), `Delete ${skill.name}`)));
}

function skillsSection() {
  const list = listOf("list_skills", "");
  const add = action("New skill…", () => openSkill({ name: "", description: "", instructions: "", bots: [], on: true }));
  add.dataset.key = "new-skill";
  return [
    setting("Your skills", add, "A skill saves a long request once. Type / and its name in a chat, or say “run” and its name."),
    element("div", { className: "skills" }, ...(list?.length ? list.map(skillRow) : [element("p", { className: "muted log-empty" }, list ? "No skills yet" : "Loading…")])),
    element("p", { className: "setting muted" }, "Each skill is a file in the skills folder of Crewdy, and you can edit it there. A skill that is new or changed in this folder is off until you turn it on."),
  ];
}

async function deleteSkill(skill) {
  if (!await confirmSheet(`Delete /${skill.name}?`, "Crewdy deletes the file of this skill from this computer. You cannot undo this.", "Delete")) return;
  try { await invoke("delete_skill", { name: skill.name }); } catch (error) { settingsStatus(String(error), "no"); }
  await loadSkills();
  document.querySelector('[data-key="new-skill"]')?.focus();
}

const skillSheet = {
  dialog: document.getElementById("skill"),
  name: document.getElementById("skill-name"),
  description: document.getElementById("skill-description"),
  instructions: document.getElementById("skill-instructions"),
  who: document.getElementById("skill-who"),
  bots: document.getElementById("skill-bots"),
  error: document.getElementById("skill-error"),
  skill: null,
};

function skillError(text) {
  skillSheet.error.textContent = text;
  skillSheet.error.hidden = !text;
}

function openSkill(skill) {
  skillSheet.skill = skill;
  document.getElementById("skill-title").textContent = skill.name ? `Edit /${skill.name}` : "New skill";
  for (const key of ["name", "description", "instructions"]) skillSheet[key].value = skill[key];
  const some = skill.bots.length > 0;
  skillSheet.who.replaceChildren(popup("Who can run it", [["all", "All bots"], ["some", "Only these bots"]], some ? "some" : "all", (value) => { skillSheet.bots.hidden = value === "all"; }));
  skillSheet.bots.hidden = !some;
  skillSheet.bots.replaceChildren(...view.bots.map((bot) => element("label", { className: "pick" },
    element("input", { type: "checkbox", value: bot.id, checked: skill.bots.includes(bot.id) }), avatar(bot, "small"), element("span", { className: "label" }, bot.name))));
  skillError("");
  skillSheet.dialog.showModal();
  skillSheet.name.focus();
}

document.getElementById("skill-form").addEventListener("input", () => skillError(""));
document.getElementById("skill-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const { skill, description, instructions } = skillSheet;
  const name = skillSheet.name.value.trim().toLowerCase().replace(/^\//, "").replace(/\s+/g, "-");
  const all = skillSheet.bots.hidden;
  const bots = all ? [] : [...skillSheet.bots.querySelectorAll("input:checked")].map((input) => input.value);
  // A save under the name of another skill would replace that skill.
  const taken = name !== skill.name && listOf("list_skills", "")?.some((other) => other.name === name);
  const [box, problem] = !name ? [skillSheet.name, "Type a name"] : taken ? [skillSheet.name, `You already have the skill ${name}`]
    : !instructions.value.trim() ? [instructions, "Type what the bot must do"] : !all && !bots.length ? [skillSheet.bots.querySelector("input"), "Choose one bot or more"] : [];
  if (problem) { box.focus(); return skillError(problem); }
  try {
    await invoke("save_skill", { skill: { ...skill, name, description: description.value.trim(), instructions: instructions.value.trim(), bots } });
    if (skill.name && skill.name !== name) await invoke("delete_skill", { name: skill.name });
  } catch (error) {
    return skillError(String(error));
  }
  skillSheet.dialog.close();
  await loadSkills();
  document.querySelector(`[data-key="skill-${name}"] button`)?.focus();
});
document.getElementById("skill-cancel").addEventListener("click", () => skillSheet.dialog.close());

const DAY_NAMES = { 0: "Forever" };

function daysPopup(label, key, choices) {
  const now = settingsSheet.values[key];
  const days = choices.includes(now) ? choices : [...choices, now].sort((a, b) => a - b);
  return popup(label, days.map((value) => [String(value), DAY_NAMES[value] ?? `${value} days`]), String(now), (value) => saveSettings({ [key]: Number(value) }));
}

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
const WHO = { you: "You", rule: "Rule", sandbox: "Sandbox", "agent review": "Agent", "no answer": "No answer" };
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
      cell(auditTime.format(new Date(line.time * 1000))), cell(nameOf(line.bot)), cell(words.name), element("td", { className: "what", title: words.text }, element("span", {}, ...words.text.split(/(\s+)/).map((word) => (word.trim() ? element("span", {}, word) : word)))),
      cell(upperFirst(firstLine(line.result)), line.result.match(/^(failed|refused)/)?.[0] ?? ""), cell(WHO[line.who] ?? line.who)))));
  return element("div", { className: "log-scroll", tabIndex: 0, role: "region", ariaLabel: "Activity log", dataset: { key: "log-scroll" } }, table);
}

function logSection() {
  const filter = (key) => (value) => { audit[key] = value; audit.rows = null; renderSettings(); loadAudit(false); };
  const scroll = document.querySelector(".log-scroll")?.scrollTop ?? 0;
  const table = logTable();
  requestAnimationFrame(() => { table.scrollTop = scroll; });
  const more = action("Load more", () => loadAudit(true));
  if (audit.more) table.append(element("div", { className: "log-more" }, more));
  return [
    element("div", { className: "log-tools" },
      popup("Bot", [["", "All bots"], ...view.bots.map((bot) => [bot.id, bot.name])], audit.bot, filter("bot")),
      popup("Tool", [["", "All tools"], ...[...audit.tools].sort().map((tool) => [tool, toolWords({ name: tool, input: "" }).name])], audit.tool, filter("tool")),
      element("span", { className: "grow" }),
      action("Export CSV", async () => {
        try { settingsStatus(`Saved to ${await invoke("export_audit", {})}`, "ok"); } catch (error) { settingsStatus(String(error), "no"); }
      })),
    table,
    setting("Keep the log", daysPopup("Keep the log", "audit_days", [30, 90, 180, 365]), "Crewdy writes this log, not the bots. No row can change."),
  ];
}

// The data that a section reads when it opens.
async function loadSection() {
  if (PANES[settingsSheet.section]) return PANES[settingsSheet.section].load?.();
  if (settingsSheet.section === "Activity log") return loadAudit(false);
  if (settingsSheet.section === "Skills") return loadSkills();
  if (settingsSheet.section !== "Rules") return;
  try { settingsSheet.rules = await invoke("list_rules", { bot: null }); } catch (error) { return settingsStatus(String(error), "no"); }
  renderSettings();
}

// You cannot undo a clear, so the first click only asks, as a macOS destructive button does.
function clearButton() {
  const button = action("Clear all chats", async () => {
    if (!button.classList.contains("confirm")) {
      button.classList.add("confirm");
      button.textContent = "Click again to clear";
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

const settingsToTop = () => { document.getElementById("settings-scroll").scrollTop = 0; };

function renderSettings() {
  const nav = SECTIONS.flatMap((names) => [element("hr", { role: "presentation" }), ...names.map((name) => {
    const tab = element("button", { type: "button", role: "tab", ariaSelected: String(name === settingsSheet.section) }, name);
    tab.addEventListener("click", () => { settingsSheet.section = name; settingsStatus(""); renderSettings(); settingsToTop(); loadSection(); });
    return tab;
  })]).slice(1);
  document.getElementById("settings-nav").replaceChildren(...nav);
  document.getElementById("settings-title").textContent = settingsSheet.section;
  const body = document.getElementById("settings-body");
  keepFocus(body, () => body.replaceChildren(...(PANES[settingsSheet.section]?.body ?? SECTION_BODY[settingsSheet.section])()));
}

// draws is false for a control that must keep its node after a change.
async function saveSettings(change, draws = true) {
  const next = { ...settingsSheet.values, ...change };
  try {
    await invoke("set_settings", { settings: next });
    settingsSheet.values = next;
    settingsStatus("");
  } catch (error) {
    settingsStatus(String(error), "no");
  }
  if (draws) renderSettings();
}

async function openSettings(section) {
  settingsSheet.values = await invoke("settings");
  if (section) settingsSheet.section = section;
  settingsStatus("");
  renderSettings();
  loadSection();
  if (!settingsSheet.dialog.open) settingsSheet.dialog.showModal();
  settingsToTop();
}

// Keyboard shortcuts and About.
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
  const items = sidebarItems();
  if (!items.length) return;
  const index = items.findIndex((item) => item.id === view.page);
  openBot((index + step + items.length) % items.length);
}

async function toggleListening() {
  if (!view.models) return openSetup();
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
  if (!command || (QUICK && !QUICK_COMMANDS.includes(command))) return;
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
  ["Add a bot", "add-bot"], ["Import a bot", "import"], ["New group", "new-group"], ["New channel", "new-channel"], ["Tasks", "tasks"], ["Pages", "pages"], ["Connect apps", "apps"], ["Settings", "settings"], ["Setup checklist", "setup"], ["Usage of your plans", "usage"], ["Say that you are away or back", "away"], ["Keyboard shortcuts", "shortcuts"],
  ["Pause or resume listening", "toggle-listening"], ["Stop speaking", "hush"], ["Copy last reply", "copy-reply"], ["Share this chat", "share"],
  ["Show or hide the sidebar", "toggle-sidebar"], ["Show or hide the details", "toggle-details"], ["Help center", "help"], ["Report a problem", "feedback"], ["About Crewdy", "about"],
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
  const chats = view.chats.map((chat) => ({
    group: "Groups and channels", label: chat.name, hint: chat.archived ? "Archived" : KIND_NAMES[chat.kind], lead: face(chat, "small"), run: () => openPage(chat.id) }));
  const commands = PALETTE_COMMANDS.map(([label, command]) => ({
    group: "Commands", label, hint: KEYS[command] ?? "", lead: null, run: command === "share" ? () => document.getElementById("share").click() : COMMANDS[command] }));
  return [...bots, ...chats, ...commands];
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
  const assistant = botOf(hit.bot);
  const place = chatOf(mainOf(hit.chat));
  return { group: "Messages", label: hit.line, hint: `${nameOf(hit.bot)}${place ? ` in ${place.name}` : ""}${isAside(hit.chat) ? " on the side" : ""} · ${age(hit.time)}`,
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
  const assistant = currentChat();
  const reply = assistant && historyOf(assistant).findLast((exchange) => exchange.answer)?.answer;
  if (!reply) return toast("No reply to copy");
  copyText(reply).then((copied) => copied && toast("Last reply copied"));
}

// Up in an empty text box brings back the last prompt to this bot, as in a terminal and in Codex.
promptBox().addEventListener("keydown", (event) => {
  const box = promptBox();
  if (event.key !== "ArrowUp" || box.value || event.altKey || event.metaKey || event.ctrlKey || event.shiftKey) return;
  const assistant = currentChat();
  const last = assistant && historyOf(assistant).findLast((exchange) => exchange.prompt && !isRoutine(exchange) && !outsideName(exchange))?.prompt;
  if (!last) return;
  event.preventDefault();
  box.value = last;
  box.setSelectionRange(last.length, last.length);
  fitPrompt();
  renderComposer(assistant, false);
});

document.getElementById("side-search").addEventListener("click", () => openPalette());
document.getElementById("side-add").addEventListener("click", (event) => addMenu(event.currentTarget));
document.getElementById("hush").addEventListener("click", COMMANDS.hush);
document.getElementById("setup-again").addEventListener("click", runChecks);
document.getElementById("open-tasks").addEventListener("click", COMMANDS.tasks);
document.getElementById("open-pages").addEventListener("click", COMMANDS.pages);

document.getElementById("chat-menu").addEventListener("click", (event) => { const a = currentChat(); if (a) chatMenu(event.currentTarget, a); });

listen("stream", ({ payload }) => showStream(payload));
listen("notice", ({ payload }) => showNotice(payload));
listen("menu", (event) => { if (!QUICK) COMMANDS[event.payload]?.(); });
if (zoom !== 1) setZoom(zoom);
listen("changed", () => { refresh(); loadTab(); loadAside(); if (settingsShows("Phone")) loadPhone(); });
setInterval(refresh, REFRESH_MS);
refresh();
