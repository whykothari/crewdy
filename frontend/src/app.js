// Commands and events go through the Crewdy server (bridge.js). Tests with mock.js use window.__TAURI__.
const { invoke, listen } = window.crewdyBridge ?? { invoke: window.__TAURI__.core.invoke, listen: window.__TAURI__.event.listen };

const REFRESH_MS = 3000;
const PHOTO_SIZE = 256;
const TAKES = 5;
const TOAST_MS = 2500;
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
const TINTS = ["#2563eb", "#7c3aed", "#059669", "#ea580c", "#db2777", "#475569"];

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

function tint(bot) {
  const sum = [...bot].reduce((total, char) => total + char.charCodeAt(0), 0);
  return TINTS[sum % TINTS.length];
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

// With no avatar, the first letter of the name shows on the tint.
function avatar(assistant, size = "") {
  const url = photoOf(assistant);
  const node = element("span", { className: `avatar ${size}` },
    url ? element("img", { src: url, alt: "" }) : assistant.name[0]);
  node.style.setProperty("--tint", tint(assistant.id));
  return node;
}

function historyOf(assistant) {
  return view.history[assistant.id] ?? [];
}

function exchangeOf(assistant) {
  return historyOf(assistant).at(-1) ?? { prompt: "", answer: "" };
}

function lastTime(assistant) {
  const exchange = historyOf(assistant).at(-1);
  return exchange ? Math.max(exchange.time, exchange.answered ?? 0) : 0;
}

function preview(assistant) {
  const exchange = exchangeOf(assistant);
  if (exchange.answer) return exchange.answer;
  if (exchange.prompt) return exchange.prompt;
  return "No messages yet";
}

function toast(text) {
  const node = document.getElementById("toast");
  node.textContent = text;
  node.hidden = false;
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => { node.hidden = true; }, TOAST_MS);
}

// The avatar with its marks: a star on the primary bot and a dot on a bot with an unread reply.
function markedAvatar(assistant, size = "") {
  return element("span", { className: "avatar-wrap" }, avatar(assistant, size),
    assistant.primary ? element("span", { className: "badge star", title: "Primary bot", ariaLabel: "Primary bot" }, "★") : "",
    assistant.unread ? element("span", { className: "badge unread", ariaLabel: "Unread" }) : "");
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
  const label = `${assistant.name}${assistant.primary ? ", primary bot" : ""}${assistant.unread ? ", unread" : ""}`;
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
  speak: "M4 10v4h3l5 4V6L7 10zM16 9a4 4 0 0 1 0 6M18.5 6.5a7.5 7.5 0 0 1 0 11",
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

function waitingNode(assistant, since) {
  const clock = element("span", { className: "elapsed" });
  clock.dataset.since = String(since);
  tickClock(clock);
  return element("div", { className: "reply waiting", role: "status" },
    element("span", { className: "dots", ariaHidden: "true" }, element("i"), element("i"), element("i")),
    `Waiting for ${assistant.name}`, clock, element("span", { className: "slow" }, `No reply yet. Check the harness of ${assistant.name}.`));
}

// After this long, the waiting line says what to check.
const SLOW_REPLY_S = 60;

function tickClock(clock) {
  const gone = Math.max(0, Math.floor(Date.now() / 1000) - Number(clock.dataset.since));
  if (gone >= SLOW_REPLY_S) clock.parentElement?.classList.add("is-slow");
  clock.textContent = gone < 3600 ? `${Math.floor(gone / 60)}:${String(gone % 60).padStart(2, "0")}` : duration(gone);
}

setInterval(() => document.querySelectorAll(".elapsed").forEach(tickClock), 1000);

function thread(assistant) {
  const exchanges = historyOf(assistant);
  const nodes = [];
  let last = null;
  exchanges.forEach((exchange, index) => {
    const newDay = last && new Date(last * 1000).toDateString() !== new Date(exchange.time * 1000).toDateString();
    if (!last || newDay || exchange.time - last > TIME_GAP_S) nodes.push(element("p", { className: "time" }, timeLabel(exchange.time)));
    last = exchange.time;
    const final = index === exchanges.length - 1;
    if (exchange.prompt) {
      nodes.push(element("div", { className: "message you", dataset: { key: `m${index}-you` } },
        element("p", { className: "bubble you" }, exchange.prompt),
        element("div", { className: "acts" },
          actionButton("copy", "Copy", (button) => copyText(exchange.prompt, button)),
          actionButton("again", "Send again", () => send(assistant, exchange.prompt)))));
    }
    const choices = exchange.answer && exchange.choices?.length ? exchange.choices : null;
    const body = choices ? splitQuestion(exchange.answer).body : exchange.answer;
    if (exchange.prompt && exchange.answer && exchange.answered >= exchange.time) {
      nodes.push(element("p", { className: "took" }, `Replied in ${duration(exchange.answered - exchange.time)}`));
    }
    if (body) {
      nodes.push(element("div", { className: `message them${final ? " latest" : ""}`, dataset: { key: `m${index}-them` } },
        element("div", { className: "reply" }, ...markdown(body, MARKDOWN_ACTIONS)),
        element("div", { className: "acts" },
          actionButton("copy", "Copy", (button) => copyText(exchange.answer, button)),
          actionButton("speak", "Read aloud", () => invoke("speak_text", { bot: assistant.id, text: exchange.answer }).catch((error) => toast(String(error)))))));
    } else if (!exchange.answer && final) {
      nodes.push(waitingNode(assistant, exchange.time));
    }
    // Only the newest card takes a click. Older questions have their answer below them.
    if (choices && final) nodes.push(choiceCard(assistant, exchange, !sending));
  });
  return nodes;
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
  if (box.dataset.signature === signature) return;
  box.dataset.signature = signature;
  chatBot = null;
  const icon = element("span", { className: "avatar large add-avatar", ariaHidden: "true" });
  icon.innerHTML = PLUS;
  const add = element("button", { type: "button", className: "push default" }, first ? "Add Your First Bot" : "Add a Bot");
  add.addEventListener("click", () => openAddBot());
  const steps = [
    ["Give your bot a name", "Use a short name that is easy to say."],
    ["Teach the name", "Say the name 5 times, so Crewdy knows it."],
    ["Say the bot name, then your prompt", "Crewdy sends it and reads the reply aloud."],
  ];
  box.replaceChildren(first
    ? element("div", { className: "empty welcome" }, icon,
        element("p", { className: "empty-name" }, "Welcome to Crewdy"),
        element("p", {}, "Talk to your AI bots by name. Add a bot to start."),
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

function renderChat(assistant) {
  document.getElementById("title").replaceChildren(avatar(assistant, "small"), assistant.name);
  const box = document.getElementById("messages");
  const changedBot = chatBot !== assistant.id;
  const keep = box.scrollTop;
  // An unchanged thread stays as it is, so a refresh keeps a text selection and the hover actions.
  const signature = JSON.stringify([assistant.id, assistant.name, assistant.avatar, photoOf(assistant), sending, historyOf(assistant)]);
  if (signature !== box.dataset.signature) {
    box.dataset.signature = signature;
    keepFocus(box, () => box.replaceChildren(...(historyOf(assistant).length ? thread(assistant) : [emptyChat(assistant)])));
    if (changedBot || stickToEnd) box.scrollTop = box.scrollHeight;
    else box.scrollTop = keep;
  }
  if (changedBot) stickToEnd = true;
  document.getElementById("jump").hidden = stickToEnd || atEnd(box);
  document.getElementById("share").disabled = !historyOf(assistant).length;
  renderComposer(assistant, changedBot);
  chatBot = assistant.id;
}

document.getElementById("messages").addEventListener("scroll", (event) => {
  stickToEnd = atEnd(event.target);
  document.getElementById("jump").hidden = stickToEnd;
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
  const asks = historyOf(assistant).at(-1)?.choices?.length > 0;
  box.placeholder = asks ? "Type your answer, or talk about something else" : `Ask ${assistant.name} anything`;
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

// The details panel has two tabs, as the Grok Bot app has Activity.
const TABS = ["Profile", "Activity"];
let detailsTab = TABS.includes(load("details-tab", "")) ? load("details-tab", "") : TABS[0];

function chooseTab(tab, focus) {
  detailsTab = tab;
  save("details-tab", tab);
  redraw();
  if (focus) document.querySelector(`#profile [data-key="tab-${tab}"]`)?.focus();
}

// One tab stop for the bar. The arrows, Home, and End move between tabs, as in macOS and the ARIA tabs pattern.
const TAB_KEYS = { ArrowLeft: -1, ArrowRight: 1, Home: -Infinity, End: Infinity };

function tabBar() {
  const bar = element("div", { className: "tabs", role: "tablist", ariaLabel: "Details" });
  bar.append(...TABS.map((tab) => {
    const selected = tab === detailsTab;
    const button = element("button", { type: "button", role: "tab", ariaSelected: String(selected), tabIndex: selected ? 0 : -1, dataset: { key: `tab-${tab}` } }, tab);
    button.addEventListener("click", () => chooseTab(tab, false));
    return button;
  }));
  bar.addEventListener("keydown", (event) => {
    const step = TAB_KEYS[event.key];
    if (step === undefined) return;
    event.preventDefault();
    const at = TABS.indexOf(detailsTab);
    const next = Number.isFinite(step) ? (at + step + TABS.length) % TABS.length : step < 0 ? 0 : TABS.length - 1;
    chooseTab(TABS[next], true);
  });
  return bar;
}

// A bot is asleep between prompts and works while a prompt waits for its answer.
function botState(assistant) {
  const exchange = exchangeOf(assistant);
  return exchange.prompt && !exchange.answer ? "Working" : "Asleep";
}

function statusCard(assistant) {
  const state = botState(assistant);
  const art = element("div", { className: `status-art ${state.toLowerCase()}`, ariaHidden: "true" }, avatar(assistant));
  if (state === "Asleep") art.append(element("span", { className: "zz" }, "z"), element("span", { className: "zz small" }, "z"));
  return element("div", { className: "card status-card" },
    element("span", { className: "text" },
      element("p", { className: "label" }, state),
      element("p", { className: "muted" }, state === "Working" ? "Works on your last prompt" : "Waits for your next prompt")),
    art);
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

// The harness runs the bot, such as Claude Code. A harness that this build does not know stays in the list, so the select shows it.
function harnessCard(assistant) {
  const known = view.harnesses.some((harness) => harness.id === assistant.harness);
  const options = [...(known ? [] : [[assistant.harness, assistant.harness_name]]), ...view.harnesses.map((harness) => [harness.id, harness.name])];
  const select = popup("Harness", options, assistant.harness, (harness) =>
    invoke("set_harness", { bot: assistant.id, harness }).then(refresh).catch((error) => { toast(String(error)); redraw(); }));
  return element("div", { className: "card" }, element("div", { className: "row" }, element("span", {}, "Runs on"), select));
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

function profileTab(assistant) {
  const teach = element("button", { type: "button", className: "push wide" }, "Teach wake name…");
  teach.addEventListener("click", () => openTeach(assistant, assistant.name));
  const taught = assistant.has_word && !assistant.name_problem;
  return [
    element("div", { className: "who" }, photoButton(assistant), nameLine(assistant)),
    element("p", { className: "section" }, "Status"),
    statusCard(assistant),
    element("p", { className: "section" }, "Harness"),
    harnessCard(assistant),
    group("voice", "Configure voice", true, `${assistant.voice ?? "System voice"}, ${assistant.speed.toFixed(1)}x`, voiceCard(assistant)),
    group("wake", "Configure wake", taught, "",
      element("div", { className: "card wake" },
        row("Wake name", taught, "Taught", assistant.name_problem ? "Rename the bot" : "Not taught")),
      ...(assistant.name_problem ? [element("p", { className: "muted note" }, assistant.name_problem)] : []),
      teach)];
}

const clock = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });

function activityTab(assistant) {
  const items = historyOf(assistant).slice().reverse().map((exchange) => element("li", { className: "card activity" },
    element("p", { className: "muted time" }, clock.format(new Date(exchange.time * 1000))),
    ...(exchange.prompt ? [element("p", { className: "said" }, exchange.prompt)] : []),
    element("p", { className: exchange.answer ? "answer" : "answer muted" }, exchange.answer || `Waiting for ${assistant.name}…`)));
  return items.length
    ? [element("ol", { className: "activity-list", ariaLabel: "Activity" }, ...items)]
    : [element("p", { className: "tab-empty" }, `Prompts and replies with ${assistant.name} show up here`)];
}

function renderDetails(assistant) {
  const body = { Profile: profileTab, Activity: activityTab }[detailsTab](assistant);
  const profile = document.getElementById("profile");
  keepFocus(profile, () => profile.replaceChildren(tabBar(), ...body));
}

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

// The avatar editor, under the avatar: an uploaded photo, cropped to a 256 px PNG.
const editor = {
  node: document.getElementById("avatar-editor"),
  assistant: null,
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

async function saveAvatar(canvas) {
  try {
    await invoke("set_avatar", { bot: editor.assistant.id, png: canvas.toDataURL("image/png").split(",")[1] });
    closeEditor();
    await refresh();
  } catch (error) {
    toast(`Could not use this image. ${error}`);
  }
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
      editorButton("Set Avatar", () => saveAvatar(photoPng()), true))];
}

function renderEditor() {
  const reset = element("button", { type: "button", className: "reset", disabled: !editor.assistant.avatar }, "Reset");
  reset.addEventListener("click", async () => { await removeAvatar(editor.assistant); closeEditor(); });
  editor.node.replaceChildren(
    element("div", { className: "editor-head" }, element("p", { className: "editor-title" }, "Avatar"), reset),
    element("div", { className: "editor-body" }, ...uploadBody()));
}

function openEditor(assistant) {
  editor.assistant = assistant;
  renderEditor();
  editor.node.hidden = false;
  const box = document.querySelector(".photo").getBoundingClientRect();
  const width = editor.node.offsetWidth;
  editor.node.style.left = `${Math.min(window.innerWidth - width - 8, Math.max(8, box.left + box.width / 2 - width / 2))}px`;
  // A short window keeps the whole editor on screen, even if it covers the avatar.
  editor.node.style.top = `${Math.max(8, Math.min(box.bottom + 10, window.innerHeight - editor.node.offsetHeight - 8))}px`;
  editor.node.querySelector(".editor-body button").focus();
}

function closeEditor() {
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
  const run = (action) => async () => { closeBotMenu(); await action(); };
  const call = (command, args) => () => invoke(command, { bot: assistant.id, ...args }).then(refresh).catch((error) => toast(String(error)));
  const onPage = (action) => async () => { await openPage(assistant.id); action(); };
  const groups = [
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
      assistant.avatar ? ["image", "Remove Avatar", () => removeAvatar(assistant)] : null,
    ],
    [
      assistant.hidden
        ? ["show", "Show in Sidebar", call("set_hidden", { hidden: false })]
        : ["hide", "Hide from Sidebar", call("set_hidden", { hidden: true })],
      assistant.primary
        ? ["swap", "Replace with Different Bot", () => choosePrimary(assistant)]
        : ["trash", "Delete", () => confirmDelete(assistant), "danger"],
    ],
  ];
  const nodes = [];
  for (const group of groups.map((items) => items.filter(Boolean)).filter((items) => items.length)) {
    if (nodes.length) nodes.push(element("hr", { role: "separator" }));
    for (const [iconName, label, action, tone] of group) {
      const item = element("button", { type: "button", role: "menuitem", className: tone ?? "" }, menuIcon(iconName), label);
      item.addEventListener("click", run(action));
      nodes.push(item);
    }
  }
  botMenuNode.replaceChildren(...nodes);
  botMenuNode.hidden = false;
  const box = botMenuNode.getBoundingClientRect();
  botMenuNode.style.left = `${Math.min(event.clientX, innerWidth - box.width - 8)}px`;
  botMenuNode.style.top = `${Math.max(8, Math.min(event.clientY, innerHeight - box.height - 8))}px`;
  botMenuNode.querySelector("button").focus();
}

botMenuNode.addEventListener("keydown", (event) => {
  const items = [...botMenuNode.querySelectorAll("button")];
  const index = items.indexOf(document.activeElement);
  if (event.key === "Escape") { event.stopPropagation(); closeBotMenu(); }
  if (event.key === "ArrowDown" || event.key === "ArrowUp") {
    event.preventDefault();
    items[(index + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length].focus();
  }
});
document.addEventListener("pointerdown", (event) => { if (!botMenuNode.hidden && !event.target.closest("#bot-menu")) closeBotMenu(); });
window.addEventListener("blur", closeBotMenu);

// A sheet that asks once before a step that cannot be undone. It resolves true only for the red button.
function confirmSheet(title, text, ok) {
  const dialog = document.getElementById("confirm");
  document.getElementById("confirm-title").textContent = title;
  document.getElementById("confirm-text").textContent = text;
  document.getElementById("confirm-ok").textContent = ok;
  dialog.returnValue = "";
  dialog.showModal();
  return new Promise((resolve) => dialog.addEventListener("close", () => resolve(dialog.returnValue === "ok"), { once: true }));
}

async function confirmDelete(assistant) {
  const yes = await confirmSheet(`Delete ${assistant.name}?`,
    `Crewdy removes ${assistant.name}, its wake name, avatar, and chat from this computer. You cannot undo this.`, "Delete");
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

async function refresh() {
  view = await invoke("view");
  follow(view.page);
  // Draw again only on change, so hover and clicks are not lost every few seconds.
  const json = JSON.stringify(view);
  if (json === shown) return;
  shown = json;
  redraw();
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
  // A rename in progress keeps its text box until the person ends it.
  if (document.querySelector(".rename-box")) return renderSidebar();
  const assistant = view.bots.find((a) => a.id === view.page);
  renderSidebar();
  // With no bot open, the page shows the welcome, and the details panel has nothing to show.
  document.body.classList.toggle("no-bot", !assistant);
  applyWidth("details");
  if (!assistant) return renderWelcome();
  renderChat(assistant);
  renderDetails(assistant);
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

// Add Bot: a name, which is also the wake word, and a harness. Then Teach wake name opens for the new bot.
const add = {
  dialog: document.getElementById("add-bot"),
  name: document.getElementById("add-name"),
  harness: document.getElementById("add-harness"),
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
  add.harness.replaceChildren(...view.harnesses.map((harness) => element("option", { value: harness.id }, harness.name)));
  add.submit.disabled = false;
  addError("");
  const ideas = wakeIdeas(null);
  add.name.placeholder = ideas[0] ? `For example, ${ideas[0]}` : "";
  drawIdeas(document.getElementById("add-ideas"), null, (name) => { add.name.value = name; addError(""); add.name.focus(); });
  add.dialog.showModal();
  add.name.focus();
}

async function submitAddBot() {
  const name = add.name.value.trim();
  if (!name) return addError("Type a name for the bot");
  add.submit.disabled = true;
  try {
    const id = await invoke("add_bot", { name, harness: add.harness.value });
    add.dialog.close();
    await openPage(id);
    const assistant = view.bots.find((a) => a.id === id);
    if (assistant) openTeach(assistant, assistant.name);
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
const SECTIONS = ["General", "Appearance", "Voice", "Listening", "Privacy"];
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
  Privacy: () => [
    element("p", { className: "muted" }, "Crewdy listens on this computer. Only the text of a prompt goes to the harness of your bot."),
    setting("Activity", clearButton(), "The prompts and replies that Crewdy keeps since it started."),
    setting("Privacy policy", action("Open", () => invoke("open_link", { name: "privacy" }))),
  ],
};

// You cannot undo a clear, so the first click only asks, as a macOS destructive button does.
function clearButton() {
  const button = action("Clear Activity", async () => {
    if (!button.classList.contains("confirm")) {
      button.classList.add("confirm");
      button.textContent = "Click Again to Clear";
      settingsStatus("This clears the activity of all bots. You cannot undo this.", "no");
      return;
    }
    await invoke("clear_history");
    settingsStatus("Activity cleared", "ok");
    await refresh();
    renderSettings();
  });
  return button;
}

function renderSettings() {
  const nav = SECTIONS.map((name) => {
    const tab = element("button", { type: "button", role: "tab", ariaSelected: String(name === settingsSheet.section) }, name);
    tab.addEventListener("click", () => { settingsSheet.section = name; settingsStatus(""); renderSettings(); });
    return tab;
  });
  document.getElementById("settings-nav").replaceChildren(...nav);
  document.getElementById("settings-title").textContent = settingsSheet.section;
  document.getElementById("settings-body").replaceChildren(...SECTION_BODY[settingsSheet.section]());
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
const palette = { dialog: document.getElementById("palette"), input: document.getElementById("palette-input"), list: document.getElementById("palette-list"), items: [], active: 0 };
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

function renderPalette() {
  const query = palette.input.value.trim().toLowerCase();
  palette.items = paletteEntries()
    .map((entry, order) => ({ ...entry, score: paletteScore(entry.label, query), order }))
    .filter((entry) => entry.score > 0)
    .sort((a, b) => b.score - a.score || a.order - b.order);
  palette.active = Math.min(palette.active, Math.max(0, palette.items.length - 1));
  palette.list.replaceChildren(...(palette.items.length ? palette.items.flatMap((entry, index) => {
    const row = element("li", { id: `palette-${index}`, role: "option", ariaSelected: String(index === palette.active) },
      entry.lead ?? element("span", { className: "lead" }), element("span", { className: "label" }, entry.label),
      entry.hint ? element("span", { className: "hint" }, entry.hint) : "");
    row.addEventListener("mousemove", () => { if (palette.active !== index) { palette.active = index; renderPalette(); } });
    row.addEventListener("click", () => runPalette(index));
    // Group labels only on the full list: a search sorts by match, so groups would mix.
    const head = !query && entry.group && entry.group !== palette.items[index - 1]?.group;
    return head ? [element("li", { className: "palette-group", role: "presentation" }, entry.group), row] : [row];
  }) : [element("li", { className: "palette-empty" }, "No bot or command matches")]));
  palette.input.setAttribute("aria-activedescendant", palette.items.length ? `palette-${palette.active}` : "");
  document.getElementById(`palette-${palette.active}`)?.scrollIntoView({ block: "nearest" });
}

function openPalette(mode = null) {
  if (!view || palette.dialog.open) return;
  palette.mode = mode?.entries ? mode : null;
  palette.input.placeholder = palette.mode?.placeholder ?? "Go to a bot or run a command";
  palette.input.value = "";
  palette.active = 0;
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

palette.input.addEventListener("input", () => { palette.active = 0; renderPalette(); });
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
  const last = assistant && historyOf(assistant).findLast((exchange) => exchange.prompt)?.prompt;
  if (!last) return;
  event.preventDefault();
  box.value = last;
  box.setSelectionRange(last.length, last.length);
  fitPrompt();
  renderComposer(assistant, false);
});

document.getElementById("side-search").addEventListener("click", () => openPalette());
document.getElementById("side-add").addEventListener("click", () => openAddBot());

listen("menu", (event) => COMMANDS[event.payload]?.());
if (zoom !== 1) setZoom(zoom);
listen("changed", refresh);
setInterval(refresh, REFRESH_MS);
refresh();
