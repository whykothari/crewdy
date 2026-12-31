// The island at the notch: which bot works, which one needs the person, and a list of all of them under the mouse.
const { invoke, listen } = window.crewdyBridge ?? { invoke: window.__TAURI__.core.invoke, listen: window.__TAURI__.event.listen };

const OPEN_WIDTH = 400;
const ROWS = 5;
// A screen with no notch has this height for the island.
const PLAIN_HEIGHT = 28;
// An action with a longer text is not clear in this small space, so the person reads it in Crewdy.
const DETAIL_LIMIT = 160;
// The buttons can come under the mouse in the moment of a click, so they wait this long.
const CALM_MS = 700;
const REFRESH_MS = 10_000;

const island = document.getElementById("island");
const list = document.getElementById("list");
// In a browser there is no notch and no app that watches the mouse, so the page does it.
let place = window.__CREWDY_ISLAND__ ?? { open: false, notch_width: 180, notch_height: 32 };
let view = null;
// When each action came on the open island.
const came = new Map();
const photos = new Map();
let problem = { id: "", text: "" };

function face(bot) {
  const { letter, color, hex } = bot.mascot;
  const photo = photos.get(bot.id);
  if (bot.avatar && photo?.version !== bot.avatar) {
    photos.set(bot.id, { version: bot.avatar, url: null });
    invoke("avatar", { bot: bot.id }).then((url) => { photos.set(bot.id, { version: bot.avatar, url }); draw(); }).catch(() => {});
  }
  const url = bot.avatar && photo?.url;
  const node = element("span", { className: "face" }, element("img", { src: url || `brand/mascot/${letter}/${color}.webp`, alt: "", decoding: "sync", draggable: false }));
  node.style.setProperty("--tint", hex);
  return node;
}

const bars = (kind) => element("span", { className: `bars ${kind}` }, element("i"), element("i"), element("i"));

function microphone() {
  const box = element("span");
  box.innerHTML = '<svg viewBox="0 0 24 24"><rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/></svg>';
  return box.firstChild;
}

const speaks = (bot) => view.speaking === bot.id || view.answering === bot.id;
// The bots in the order that the person cares about.
const RANKS = [(bot) => bot.needs > 0, speaks, (bot) => bot.state === "working", (bot) => bot.unread];
const rank = (bot) => { const at = RANKS.findIndex((test) => test(bot)); return at < 0 ? RANKS.length : at; };
const ranked = () => view.bots.filter((bot) => !bot.hidden || rank(bot) < RANKS.length).map((bot, order) => ({ bot, order, rank: rank(bot) })).sort((a, b) => a.rank - b.rank || a.order - b.order);

function lineOf(bot) {
  const turn = view.history[bot.id]?.findLast((item) => item.status !== "note");
  if (bot.needs) return bot.state === "waiting" ? "Needs your approval" : "Has a question for you";
  if (view.speaking === bot.id) return "Speaks now";
  if (view.answering === bot.id) return "Listens for your answer";
  if (bot.state === "working") return turn?.status === "working" && turn.prompt ? turn.prompt : "Working";
  return turn?.answer || turn?.error || "No messages yet";
}

function mark(bot) {
  if (bot.needs) return element("span", { className: "count" }, String(bot.needs));
  if (speaks(bot)) return bars("voice");
  if (bot.state === "working") return bars("work");
  return bot.unread ? element("span", { className: "dot", title: "New reply" }) : "";
}

const openChat = (page) => invoke("show_app", { page }).catch(() => {});

function row(bot, line, end, page = bot.id) {
  const button = element("button", { type: "button", className: "row", title: `Open ${bot.name} in Crewdy`, dataset: { bot: bot.id } }, face(bot),
    element("span", { className: "text" }, element("p", { className: "name" }, bot.name), element("p", { className: `line${bot.needs ? " wait" : ""}` }, line)), end);
  button.addEventListener("click", () => openChat(page));
  return button;
}

async function decide(ask, decision) {
  problem = { id: "", text: "" };
  try { await invoke("decide_approval", { id: ask.id, decision }); } catch (error) { problem = { id: ask.id, text: String(error) }; }
  await refresh();
  draw();
}

// An action that the person can judge here: all of it shows, and it deletes, sends, and pays nothing.
const isClear = (ask) => !ask.sensitive && !ask.has_file && !ask.warnings.length && ask.detail.length <= DETAIL_LIMIT && ask.detail.split("\n").length <= 3;

function askCard(ask) {
  const bot = view.bots.find((item) => item.id === ask.bot);
  if (!bot) return "";
  if (!came.has(ask.id)) {
    came.set(ask.id, Date.now());
    setTimeout(draw, CALM_MS);
  }
  const calm = Date.now() - came.get(ask.id) >= CALM_MS - 5;
  const button = (label, run, main = "") => {
    const node = element("button", { type: "button", className: `push ${main}`, disabled: !calm }, label);
    node.addEventListener("click", run);
    return node;
  };
  const open = button("Open in Crewdy", () => openChat(ask.chat), "main");
  return element("div", { className: "ask", role: "group", ariaLabel: `${bot.name} asks: ${ask.title}` }, row(bot, ask.title, "", ask.chat),
    ...(isClear(ask)
      ? [element("pre", {}, ask.detail), element("div", { className: "buttons" }, button("Refuse", () => decide(ask, "refuse")), button("Allow once", () => decide(ask, "once"), "main"))]
      : [element("div", { className: "buttons" }, open)]),
    problem.id === ask.id ? element("p", { className: "problem", role: "alert" }, problem.text) : "");
}

function drawList(bots) {
  // The oldest action first. The others wait in the row of their bot.
  const ask = [...view.approvals].sort((a, b) => a.created - b.created)[0];
  const others = bots.filter(({ bot }) => bot.id !== ask?.bot || bot.needs > 1);
  const shown = others.slice(0, ROWS - (ask ? 1 : 0));
  list.replaceChildren(ask ? askCard(ask) : "", ...shown.map(({ bot }) => row(bot, lineOf(bot), mark(bot))),
    others.length > shown.length ? element("p", { className: "more" }, `and ${others.length - shown.length} more`) : "",
    bots.length ? "" : element("p", { className: "more" }, "No bots in your crew yet"));
}

let size = "";

function draw() {
  if (!view) return;
  const bots = ranked();
  const first = bots.find((item) => item.rank < RANKS.length)?.bot;
  const active = view.typing || Boolean(first);
  const ear = place.notch_height || PLAIN_HEIGHT;
  if (!place.open) came.clear();
  if (view.typing) {
    document.getElementById("left").replaceChildren(microphone());
    document.getElementById("right").replaceChildren(bars("voice"));
  } else if (first) {
    document.getElementById("left").replaceChildren(face(first));
    document.getElementById("right").replaceChildren(mark(first));
  }
  // With nothing to say, only the notch is there. A screen with no notch shows nothing.
  const nothing = !active && !place.notch_width;
  const open = place.open && !nothing;
  island.classList.toggle("open", open);
  island.classList.toggle("empty", nothing);
  island.style.setProperty("--ear", `${ear}px`);
  island.style.setProperty("--top", `${place.notch_height || 6}px`);
  list.hidden = !open;
  if (open) drawList(bots);
  const width = nothing ? 0 : open ? OPEN_WIDTH : place.notch_width + (active ? 2 * (ear + 8) : 0);
  const height = nothing ? 0 : open ? (place.notch_height || 6) + list.offsetHeight : ear;
  if (size === `${width} ${height}`) return;
  size = `${width} ${height}`;
  island.style.setProperty("--width", `${width}px`);
  island.style.setProperty("--height", `${height}px`);
  invoke("island_shape", { width, height }).catch(() => {});
}

let shown = "";

async function refresh() {
  view = await invoke("view");
  const json = JSON.stringify([view.bots, view.approvals, view.speaking, view.answering, view.typing, view.history]);
  if (json === shown) return;
  shown = json;
  draw();
}

const update = () => refresh().catch(() => {});

if (!window.__CREWDY_ISLAND__) {
  for (const [event, open] of [["pointerenter", true], ["pointerleave", false]]) island.addEventListener(event, () => { place = { ...place, open }; draw(); });
}
listen("island", ({ payload }) => { place = payload; draw(); });
listen("changed", update);
setInterval(update, REFRESH_MS);
update();
