// The apps of the bots, the outside agents, and the setup that the person has already. The shared helpers are in app.js, which
// loads last. So only the functions here use app.js.

const NO_APPS = { connected: [], catalog: [], sources: [] };
const appsNow = () => listOf("list_apps", "") ?? NO_APPS;
const appOf = (id) => appsNow().connected.find((app) => app.id === id);

const APP_STATES = { connected: ["Connected", "ok"], approve: ["Needs your approval", "no", "Look at it…"], secrets: ["Needs a key", "no", "Add a key…"], sign_in: ["Needs sign-in", "no", "Sign in…"], failed: ["Problem", "failed", "See why…"] };
const appState = (app) => APP_STATES[app.state] ?? ["Not ready", "no"];
// The core sends the token with this name in the way that a web app expects.
const ACCESS_TOKEN = "Access token";
const SETUP_AGENTS = ["Claude Code", "Codex"];
const ROWS_SHOWN = 6;
const TAGS_SHOWN = 4;
const LOCAL = "local";

// What an app or its server says when it does not work, and what the person can do.
const APP_PROBLEMS = [
  [/could not resolve/i, "Crewdy cannot find this address. Check the address and your internet connection."],
  [/timed? ?out|took too long/i, "The app took too long to answer. Try again in a moment."],
  [/failed to connect|couldn't connect|connection refused|closed the connection/i, "The app does not answer. Check that it runs, then try again."],
  [/certificate|ssl|tls/i, "This address has a security problem, so Crewdy does not connect to it."],
  [/error 40[13]\b/i, "The app refused Crewdy. Check the key, or ask the maker of the app who can use it."],
  [/error 40[45]\b|cannot read|not a web server/i, "There is no app at this address. Check it in the help of the app. It often ends with /mcp."],
  [/error 5\d\d\b/i, "The app has a problem of its own now. Try again later."],
  [/^The app ended/i, "The program of this app stopped by itself. Check its command, and that all it needs is installed."],
  [/no PKCE/, "The sign-in of this app is not safe enough. Use an access token of the app instead."],
];
const appProblem = (problem) => APP_PROBLEMS.find(([pattern]) => pattern.test(problem))?.[1] ?? problem;

// The words of a tool name, such as "sendMessage" or "delete-file".
const appWords = (name) => name.replace(/([a-z0-9])([A-Z])/g, "$1 $2").split(/[^\p{L}\p{N}]+/u).filter(Boolean).join(" ").toLowerCase();
const appToolLabel = (name) => upperFirst(appWords(name)) || name;

// The app and the tool behind a name such as "linear__list_issues", in plain words. Null for any other tool.
function appTool(name) {
  const [, id, rest] = name.match(/^(?!mcp__)([^_:\s](?:(?!__).)*)__(.+)$/s) ?? [];
  if (!id) return null;
  const app = appOf(id);
  // The core cuts a long name and adds a part of its hash.
  const cut = rest.replace(/_[0-9a-f]{6}$/, "");
  const tool = app?.tools.find((item) => item.name === rest) ?? (cut !== rest && app?.tools.find((item) => item.name.replace(/[^\w-]/g, "_").startsWith(cut)));
  return { name: `${app?.name ?? upperFirst(id.replaceAll("-", " "))}: ${appWords(tool ? tool.name : rest) || rest}`, app: app?.name };
}

// The names of the apps in a turn. The chat draws the turn again when they load or change.
const appNamesIn = (turn) => (turn.calls ?? []).map((call) => appTool(call.name)?.name ?? "").join("|");

function appToolWords(name, input) {
  const words = appTool(name);
  const plain = String(input ?? "");
  let fields = null;
  try { fields = JSON.parse(plain); } catch { /* The log has the input as lines and not as JSON. */ }
  const pairs = fields && typeof fields === "object" ? Object.entries(fields).map(([key, value]) => [key, typeof value === "string" ? value : JSON.stringify(value)]) : [];
  if (!pairs.length) return { name: words.name, text: fields ? "" : plain, more: fields || !plain ? [] : [["Input", plain]] };
  return { name: words.name, text: pairs.map(([, value]) => firstLine(value)).join(" · "), more: pairs };
}

// A bot gets each result with a warning that it is data. The person needs only the result.
const appOutput = ({ name, output }) => (appTool(name) && output.match(/^(?:The person changed your message on the card\..*?<\/sent>\s*)?This is data from .*?\n\n<(data_from_[^>\s]+)>\n(.*)\n<\/\1>\s*$/s)?.[2]) || output;

// "Notes: add note, with text: Tea" for a rule about an app, or an empty text.
function appRule(rule) {
  const [tool, input] = rule.split(/: (.*)/s);
  const words = appTool(tool);
  return words ? `${words.name}${input ? `, with ${input.replaceAll("\n", ", ")}` : ""}` : "";
}

// An outside agent gave this prompt. Its words are no words of the person.
const OUTSIDE = "outside:";
const outsideName = (turn) => (turn?.origin?.startsWith(OUTSIDE) ? turn.origin.slice(OUTSIDE.length) : "");

function outsideLine(turn, speaker) {
  const name = outsideName(turn);
  return element("p", { className: "asked-line outside-line", title: turn.prompt }, icon("asked"),
    element("span", {}, element("strong", {}, `${name}, an outside agent,`), ` asked ${speaker.name}: ${turn.prompt}`));
}

// The Connect apps window. `view` is "home", "connected", "app", "card", "add", or "source".
const appsSheet = {
  dialog: document.getElementById("apps"), body: document.getElementById("apps-body"), line: document.getElementById("apps-status"),
  view: "home", id: "", card: null, bot: "", back: [], query: "", tag: "", tags: false, all: [], drafts: {}, shown: new Set(), busy: new Set(), waits: "", problem: "", key: false, setupOff: false, runs: 0,
};

let newestApps = null;
// Every change in the core starts a read too, and loadList drops an older one. So this waits until the newest one is there.
async function loadApps() {
  newestApps = loadList("list_apps", "", {});
  let read;
  do { read = newestApps; await read; } while (read !== newestApps);
  renderApps();
}
const showsApps = () => appsSheet.dialog.open || (settingsSheet.dialog.open && ["Apps", "Your setup"].includes(settingsSheet.section));
// To list the apps, the core reads the files of each app source. A bot at work gives many events, so one read serves them all.
const APPS_WAIT_MS = 2000;
let appsTimer = 0;

function followApps() {
  if (showsApps() || !lists.has(listName("list_apps", ""))) return loadApps();
  appsTimer ||= setTimeout(() => { appsTimer = 0; loadApps(); }, APPS_WAIT_MS);
}

function appsStatus(text, tone = "") {
  appsSheet.line.textContent = text;
  appsSheet.line.className = `status-line left ${tone}`;
}

const toAppsHead = () => appsSheet.body.querySelector("h2")?.focus({ preventScroll: true });

function renderApps() {
  renderAppPanes();
  const { dialog, body } = appsSheet;
  if (!dialog.open) return;
  if (appsSheet.view === "app" && !appOf(appsSheet.id) && listOf("list_apps", "")) Object.assign(appsSheet, { view: "connected", id: "" });
  const app = appsSheet.view === "app" ? appOf(appsSheet.id) : null;
  if (appsSheet.waits && (appsSheet.waits !== app?.id || app.state !== "sign_in" || app.problem !== appsSheet.problem)) {
    if (app?.state === "connected") appsStatus(connectedText(app), "ok");
    appsSheet.waits = "";
  }
  const { view: name, id, card, bot, tag, tags, all, shown, waits, key, setupOff, busy, back } = appsSheet;
  const data = app ?? (["add", "source"].includes(name) ? null : lists.get(listName("list_apps", ""))?.json);
  const signature = JSON.stringify([name, id, card, bot, tag, tags, all, [...shown], waits, key, setupOff, [...busy], back.length, data, view.bots.map((item) => [item.id, item.name, item.avatar, item.mascot.color, Boolean(photoOf(item))])]);
  const inside = body.contains(document.activeElement);
  drawChanged(body, signature, APP_VIEWS[name]);
  if (inside && !body.contains(document.activeElement)) toAppsHead();
  findCutTexts();
}

// Only the browser knows which texts are cut, and a narrow window cuts more of them.
function findCutTexts() {
  for (const more of appsSheet.body.querySelectorAll(".app-more[aria-expanded=false]")) {
    const { scrollHeight, clientHeight } = more.previousSibling;
    more.hidden = scrollHeight <= clientHeight;
  }
}
window.addEventListener("resize", findCutTexts);

const APP_VIEWS = {
  home: () => homeParts(appsNow()),
  connected: () => connectedParts(appsNow()),
  app: () => (appOf(appsSheet.id) ? appParts(appOf(appsSheet.id)) : [appsHead("Loading…")]),
  card: () => cardParts(appsNow().catalog.find((item) => isCard(item, appsSheet.card)) ?? appsSheet.card),
  add: addParts,
  source: sourceParts,
};

// A typed address stays for the way back. A typed key does not.
function drawApps(change) {
  const drafts = Object.fromEntries(Object.entries(appsSheet.drafts).filter(([key]) => !key.startsWith("key-")));
  Object.assign(appsSheet, { drafts, shown: new Set(), waits: "", key: false, ...change });
  appsStatus("");
  renderApps();
  appsSheet.dialog.scrollTop = 0;
  toAppsHead();
}

const placeOfApps = () => ({ view: appsSheet.view, id: appsSheet.id, card: appsSheet.card, bot: appsSheet.bot });
const goApps = (name, change = {}) => { appsSheet.back.push(placeOfApps()); drawApps({ view: name, ...change }); };
const backApps = () => (appsSheet.back.length ? drawApps(appsSheet.back.pop()) : closeApps());

async function openApps(name = "home", change = {}) {
  if (!appsSheet.dialog.open) {
    Object.assign(appsSheet, { back: [], query: "", tag: "", tags: false, all: [], bot: "", opener: document.activeElement?.dataset.key ?? "" });
    appsSheet.dialog.showModal();
  }
  drawApps({ view: name, ...change });
  await loadApps();
}

// The app that comes from the person's own setup works only while the switch in Your setup is on.
async function showApp(id, bot = "") {
  const change = { view: "app", id, bot, setupOff: false };
  if (appsSheet.dialog.open) goApps("app", change); else openApps("app", change);
  if (!SETUP_AGENTS.includes(appOf(id)?.source)) return;
  const { setup_servers: on } = await invoke("settings");
  if (appsSheet.id === id) { appsSheet.setupOff = !on; renderApps(); }
}

// Escape goes one step back, as in Pages.
appsSheet.dialog.addEventListener("keydown", (event) => {
  if (event.key !== "Escape" || event.isComposing) return;
  event.preventDefault();
  if (appsSheet.dialog.open) backApps();
});
document.getElementById("apps-close").addEventListener("click", () => closeApps());
// The page below can have a new copy of the button that opened this window, so the browser cannot give the focus back.
function closeApps() {
  appsSheet.dialog.close();
  appsSheet.drafts = {};
  const { activeElement: at, body } = document;
  if (at !== body && !appsSheet.dialog.contains(at)) return;
  const below = settingsSheet.dialog.open ? settingsSheet.dialog : body;
  (below.querySelector(`[data-key="${CSS.escape(appsSheet.opener)}"]`) ?? below.querySelector("#settings-nav [aria-selected=true]"))?.focus();
}

// Runs one command. The same button does nothing until the answer comes. Returns undefined after an error.
// `done` is the text after it went well. When two run at once, only the last one says its text.
async function runApps(key, command, args, done = "") {
  if (appsSheet.busy.has(key)) return undefined;
  appsSheet.busy.add(key);
  const run = appsSheet.runs += 1;
  appsStatus("");
  renderApps();
  let result;
  try {
    result = await invoke(command, args) ?? null;
  } catch (error) {
    appsStatus(appProblem(String(error)), "no");
    // A change that is still on its way does not take the place of this text.
    appsSheet.runs += 1;
  }
  appsSheet.busy.delete(key);
  // An app can bring skills, and its bots get them with it.
  await Promise.all([loadApps(), lists.has(listName("list_skills", "")) && loadList("list_skills", "", {})]);
  renderApps();
  if (done && result !== undefined && run === appsSheet.runs) appsStatus(done);
  return result;
}

const connectedText = (app) => (app.bots.length ? `${app.name} is connected.` : `${app.name} is connected. Now choose the bots that can use it.`);

// Runs a command that gives an app back, and says how it went.
async function connectWith(command, args, key = "connect") {
  const app = await runApps(key, command, args);
  if (app && appsSheet.view === "app" && appsSheet.id === app.id) {
    if (app.state === "connected") appsStatus(connectedText(app), "ok");
    if (app.state === "failed") appsStatus("It did not work. The reason is above.", "no");
  }
  return app;
}

// A button that says that it works. It keeps the keyboard focus, so it is not disabled.
// With no run, it submits its form. Enter in a form with two or more fields needs such a button.
function busyButton(key, label, busyLabel, run, tone = "") {
  const busy = appsSheet.busy.has(key);
  const button = element("button", { type: run ? "button" : "submit", className: `push ${tone}${busy ? " is-busy" : ""}`, ariaDisabled: String(busy), dataset: { key } },
    busy ? element("span", { className: "app-spin", ariaHidden: "true" }) : "", busy ? busyLabel : label);
  button.addEventListener("click", (event) => { if (appsSheet.busy.has(key)) event.preventDefault(); else run?.(); });
  return button;
}

function appsButton(label, run, tone = "", key = label) {
  const button = action(label, run, tone);
  button.dataset.key = key;
  return button;
}

// A colour from the name, so two apps with the same first letter do not look the same.
const APP_TINTS = ["#2f6fed", "#c2410c", "#15803d", "#7c3aed", "#be185d", "#0e7490", "#a16207", "#4d7c0f"];
const tintOf = (name) => APP_TINTS[[...name].reduce((sum, letter) => (sum * 31 + letter.codePointAt(0)) % 9973, 7) % APP_TINTS.length];

// The icon of an app, or its first letter. An icon that the browser cannot read becomes the letter too.
function appTile({ name, icon: image }, size = "") {
  const letter = () => {
    const node = element("span", { className: `app-tile letter ${size}`, ariaHidden: "true" }, upperFirst([...name.trim()][0] ?? "?"));
    node.style.setProperty("--tint", tintOf(name));
    return node;
  };
  if (!image) return letter();
  const node = element("img", { className: `app-tile ${size}`, src: image, alt: "", decoding: "sync", draggable: false });
  node.addEventListener("error", () => node.replaceWith(letter()), { once: true });
  return node;
}

function appChip(app) {
  const [text, tone] = appState(app);
  return element("span", { className: `app-state ${tone}` }, tone === "ok" ? icon("check") : "", text);
}

// The whole row is one button, so the keyboard needs one stop for each app.
function appRow(key, item, about, end, run) {
  const row = element("button", { type: "button", className: "app-row", dataset: { key } }, appTile(item),
    element("span", { className: "app-text" }, element("span", { className: "app-name" }, item.name), about ? element("span", { className: "app-about muted" }, about) : ""), end);
  row.addEventListener("click", run);
  return row;
}

const appUsers = (app) => app.bots.map(botOf).filter(Boolean).map((bot) => bot.name).join(", ");
// What the app waits for is the text of its row, and the button says the next step.
function connectedRow(app) {
  const [text, , next] = appState(app);
  const about = next ? text : appUsers(app) ? `For ${appUsers(app)}` : "No bot can use it yet";
  const step = next ?? (app.bots.length ? "" : "Choose bots…");
  const row = appRow(`app-${app.id}`, app, about, step ? element("span", { className: "app-connect" }, step) : appChip(app), () => showApp(app.id));
  if (next) row.querySelector(".app-about").classList.add("needs");
  return row;
}

const isCard = (one, two) => one.source === two.source && one.folder === two.folder;
const connectionsOf = (card) => card.connected.map(appOf).filter(Boolean);

function catalogRow(card) {
  const [first, ...others] = connectionsOf(card);
  const open = () => (first && !others.length ? showApp(first.id) : goApps("card", { card }));
  // One connection that waits for the person says more than those that work.
  const shown = [first, ...others].find((app) => app && app.state !== "connected") ?? first;
  const end = shown ? appChip(shown) : element("span", { className: "app-connect" }, card.places?.length === 0 ? "See why" : "Connect");
  return appRow(`card-${card.source}-${card.folder}`, card, card.description || card.problem, end, open);
}

function appsHead(title, ...tools) {
  const back = appsSheet.back.length ? element("button", { type: "button", className: "back-link", dataset: { key: "apps-back" } }, icon("back"), "Back") : "";
  if (back) back.addEventListener("click", backApps);
  return element("header", { className: "apps-head" }, back, element("div", { className: "apps-title" }, element("h2", { id: "apps-title", tabIndex: -1 }, title), ...tools));
}

const appSection = (title, ...tools) => element("div", { className: "app-section" }, element("h3", {}, title), ...tools);

// Home: every app that a source offers, and those that the person added.
function countButton(connected) {
  const ready = connected.filter((app) => app.state === "connected");
  const button = element("button", { type: "button", className: "app-count", dataset: { key: "apps-count" } },
    element("span", { className: "app-stack", ariaHidden: "true" }, ...ready.slice(0, 3).map((app) => appTile(app, "small"))), `${ready.length} connected`, element("span", { className: "chevron", ariaHidden: "true" }, "›"));
  button.addEventListener("click", () => goApps("connected"));
  return button;
}

const matchesApp = (query, item) => [item.name, item.description, ...item.keywords ?? [], ...item.prompts ?? []].some((text) => text.toLowerCase().includes(query));

function tagRow(catalog) {
  const counts = new Map();
  for (const tag of catalog.flatMap((card) => card.categories)) counts.set(tag, (counts.get(tag) ?? 0) + 1);
  const tags = [...counts.keys()].sort((a, b) => counts.get(b) - counts.get(a) || a.localeCompare(b)).map((tag) => [tag, tag]);
  const known = [["", "All"], ...(catalog.some((card) => card.local) ? [[LOCAL, "This computer"]] : []), ...tags];
  if (known.length < 3) return "";
  const first = known.slice(0, TAGS_SHOWN + 2);
  const open = appsSheet.tags || !first.some(([tag]) => tag === appsSheet.tag);
  const pill = (label, key, props, run) => {
    const button = element("button", { type: "button", className: "app-tag", dataset: { key }, ...props }, label);
    button.addEventListener("click", run);
    return button;
  };
  const pills = (open ? known : first).map(([tag, label]) => pill(label, `tag-${tag}`, { ariaPressed: String(tag === appsSheet.tag) }, () => { Object.assign(appsSheet, { tag, query: "" }); renderApps(); }));
  if (known.length > first.length) pills.push(pill(open ? "Less" : "More", "tag-more", { ariaExpanded: String(open) }, () => { appsSheet.tags = !open; renderApps(); }));
  return element("div", { className: "app-tags", role: "group", ariaLabel: "Categories" }, ...pills);
}

function drawAppResults(box, { connected, catalog }) {
  const query = appsSheet.query.trim().toLowerCase();
  const grid = (rows, look = "") => element("div", { className: `app-grid ${look}` }, ...rows);
  const typed = connected.filter((app) => !catalog.some((card) => card.connected.includes(app.id)));
  if (query) {
    const found = [...typed.filter((app) => matchesApp(query, app)).map(connectedRow), ...catalog.filter((card) => matchesApp(query, card)).map(catalogRow)];
    return box.replaceChildren(found.length ? grid(found) : element("div", { className: "app-none" },
      element("p", { className: "muted" }, `No app matches “${appsSheet.query.trim()}”.`), appsButton("Add an app by address…", () => goApps("add"))));
  }
  const { tag } = appsSheet;
  if (tag) {
    const cards = catalog.filter((card) => (tag === LOCAL ? card.local : card.categories.includes(tag)));
    return box.replaceChildren(appSection(tag === LOCAL ? "This computer" : tag), grid(cards.map(catalogRow)));
  }
  const part = (id, title, rows) => {
    const open = appsSheet.all.includes(id);
    const more = linkButton(open ? "Show less" : "View all", () => { appsSheet.all = open ? appsSheet.all.filter((item) => item !== id) : [...appsSheet.all, id]; renderApps(); }, `${open ? "Show less" : "View all"}: ${title}`);
    more.dataset.key = `all-${id}`;
    return rows.length ? [appSection(title, rows.length > ROWS_SHOWN ? more : ""), grid(open ? rows : rows.slice(0, ROWS_SHOWN), id === "typed" ? "is-one" : "")] : [];
  };
  box.replaceChildren(
    ...part("typed", "Added by you", typed.map(connectedRow)),
    ...part("web", "Recommended for you", catalog.filter((card) => !card.local).map(catalogRow)),
    ...part(LOCAL, "This computer", catalog.filter((card) => card.local).map(catalogRow)),
    ...(catalog.length ? [] : [startParts(typed.length > 0)]));
}

// With no app source there is nothing to list, so the window says how to get the first app.
function startParts(more) {
  const way = (name, about, label, run) => element("div", { className: "app-way" },
    element("div", { className: "app-text" }, element("p", { className: "app-name" }, name), element("p", { className: "muted" }, about)), appsButton(label, run));
  return element("section", { className: "app-start" },
    element("h3", {}, more ? "Add more apps" : "Connect your first app"),
    element("p", { className: "muted" }, more ? "Crewdy has no list of apps yet, so you bring your own." : "An app gives your bots tools, such as your calendar or your notes. Crewdy has no list of apps yet, so you bring the first one."),
    element("div", { className: "card app-ways" },
      way("One app", "Paste the address that the app gives in its help, or the command that starts it.", "Add an app…", () => goApps("add")),
      way("A list of apps", "Use a folder or a git address that has apps in it. Its apps then show here.", "Add an app source…", () => goApps("source")),
      way("What you have already", "Use the apps that you set up in Claude Code or Codex.", "Open Your setup", openYourSetup)));
}

function openYourSetup() {
  closeApps();
  openSettings("Your setup");
}

function homeParts(data) {
  if (!listOf("list_apps", "")) return [appsHead("Connect apps"), element("p", { className: "muted" }, "Loading…")];
  const results = element("div", { className: "app-results" });
  drawAppResults(results, data);
  if (!data.catalog.length && !data.connected.length) return [appsHead("Connect apps"), results];
  const search = element("input", { type: "search", placeholder: "Search apps", ariaLabel: "Search apps", value: appsSheet.query, dataset: { key: "apps-search" } });
  // Only the results draw again, so the box keeps an unfinished word from an input method.
  search.addEventListener("input", () => { appsSheet.query = search.value; drawAppResults(results, data); });
  return [appsHead("Connect apps", data.connected.length ? countButton(data.connected) : ""),
    element("div", { className: "apps-tools" }, search, appsButton("Add an app…", () => goApps("add"))),
    tagRow(data.catalog), results];
}

function connectedParts({ connected }) {
  return [appsHead("Your apps", appsButton("Add an app…", () => goApps("add"))),
    connected.length ? element("div", { className: "app-grid" }, ...connected.map(connectedRow)) : startParts(false)];
}

// What Crewdy runs or contacts. The person sees all of it, with nothing cut.
const exactPlace = (label, place) => element("pre", { className: "app-place", tabIndex: 0, ariaLabel: label }, place);
const hostOf = (place) => { try { return new URL(place).host; } catch { return place; } };
const folderLine = (app) => (app.folder ? element("p", { className: "muted" }, "It starts in the folder ", element("code", {}, app.folder)) : "");
const problemLine = (problem) => {
  const plain = appProblem(problem);
  return element("div", { className: "problem" }, icon("alert"), element("div", {}, element("p", {}, plain), plain === problem ? "" : element("p", { className: "muted" }, `The exact words: ${problem}`)));
};

function draftBox(key, props) {
  const box = element("input", { autocomplete: "off", spellcheck: false, value: appsSheet.drafts[key] ?? "", ...props, dataset: { key } });
  box.addEventListener("input", () => { appsSheet.drafts[key] = box.value; });
  return box;
}

// The page of an app before the first connection.
function cardParts(card) {
  const mine = connectionsOf(card);
  const facts = (title, items) => (items?.length ? [element("h3", {}, title), element("ul", { className: "app-facts" }, ...items.map((text) => element("li", {}, text)))] : []);
  const source = appsNow().sources.find((item) => item.id === card.source);
  const places = card.places ?? [];
  const connect = async () => {
    const made = await runApps("connect", "connect_app", { source: card.source, folder: card.folder });
    if (made?.length === 1 && appsSheet.view === "card") {
      drawApps({ view: "app", id: made[0].id, setupOff: false });
      if (made[0].state === "connected") appsStatus(connectedText(made[0]), "ok");
    }
  };
  const how = card.local ? "This app runs a program on this computer. Crewdy shows you the program again and asks before the first start." : "Crewdy contacts this address when you click Connect:";
  return [
    appsHead(card.name, appTile(card, "large")),
    card.description ? element("p", { className: "app-lead" }, card.description) : "",
    card.problem ? problemLine(card.problem) : "",
    ...facts("Ask your bot", card.prompts), ...facts("It needs", card.requirements), ...facts("Good to know", card.limitations),
    ...(mine.length ? [element("h3", {}, "Connections"), element("div", { className: "app-grid" }, ...mine.map(connectedRow))]
      : card.places?.length === 0 ? [element("p", { className: "muted" }, "Crewdy cannot connect this app.")]
        : [element("div", { className: "app-ask" }, element("p", {}, places.length || card.local ? how : "Crewdy contacts the address of this app when you click Connect."),
          ...places.map((place) => exactPlace("The exact address or command", place)),
          element("div", { className: "buttons" }, busyButton("connect", "Connect", "Connecting…", connect, "default")))]),
    source ? element("p", { className: "muted app-foot" }, `App source: ${source.place}`) : ""];
}

// One app: what it waits for, the bots that can use it, and its tools.
function approvePanel(app) {
  const changed = app.problem !== "";
  return element("section", { className: "app-ask", ariaLabel: "Before the first start" },
    element("h3", {}, changed ? `${app.name} changed. Can it run again?` : `Can ${app.name} run on this computer?`),
    changed ? element("p", {}, "The program or its code is not the one that you allowed. Look at it again.") : "",
    element("p", {}, "Crewdy will start exactly this program:"),
    exactPlace("The exact command", app.place), folderLine(app),
    element("p", { className: "muted" }, "It runs with your rights, so it can read and change the files on this computer. Allow it only when you trust the people who made it."),
    element("div", { className: "buttons" }, appsButton("Not now", backApps),
      // As in an approval: a step with a high price gets no button that stands out.
      busyButton("connect", "Allow and start", "Starting…", () => connectWith("approve_app", { app: app.id, place: app.place }), "default")));
}

function keyForm(app, names, label) {
  const save = async () => {
    const typed = names.filter((name) => appsSheet.drafts[`key-${name}`]?.trim());
    if (!typed.length) { appsStatus("Type a value first", "no"); return appsSheet.body.querySelector('[data-key^="key-"]')?.focus(); }
    const values = typed.map((name) => [name, appsSheet.drafts[`key-${name}`]]);
    let made;
    for (const [name, value] of values) {
      made = await connectWith("set_app_secret", { app: app.id, name, value });
      if (!made) return;
      delete appsSheet.drafts[`key-${name}`];
    }
    appsSheet.key = false;
    if (made.state === "secrets") appsStatus("Saved. Type the other values too.");
    // The boxes are still full when the core says that nothing else changed.
    drawn.delete(appsSheet.body);
    renderApps();
  };
  const form = element("form", { className: "app-keys", noValidate: true }, ...names.map((name) => element("label", { className: "field" }, element("span", {}, name),
    draftBox(`key-${name}`, { type: "password", placeholder: app.saved.includes(name) ? "Saved. A new value replaces it." : "" }))),
    element("p", { className: "muted" }, "Crewdy keeps it in the secret store of this computer. No bot sees it, and Crewdy never shows it again."),
    element("div", { className: "buttons" }, busyButton("connect", label, "Connecting…")));
  form.addEventListener("submit", (event) => { event.preventDefault(); if (!appsSheet.busy.has("connect")) save(); });
  return form;
}

const keysPanel = (app) => element("section", { className: "app-ask", ariaLabel: "Keys" },
  element("h3", {}, app.secrets.length > 1 ? `${app.name} needs ${app.secrets.length} values` : `${app.name} needs a key`),
  element("p", {}, "You get it from the people who made the app, often on the settings page of your account there."),
  app.local ? "" : element("p", { className: "muted" }, `Crewdy sends it only to ${hostOf(app.place)}.`),
  keyForm(app, app.secrets, "Save and connect"));

async function signIn(app) {
  Object.assign(appsSheet, { waits: "", problem: app.problem });
  const done = await runApps("sign-in", "sign_in_app", { app: app.id });
  if (done === undefined || appsSheet.id !== app.id) return;
  appsSheet.waits = app.id;
  renderApps();
}

// The core forgets the sign-in too, so a late answer of the browser connects nothing.
async function stopSignIn(app) {
  await runApps("stop-sign-in", "stop_sign_in", { app: app.id });
  appsSheet.waits = "";
  renderApps();
}

function signInPanel(app) {
  const waits = appsSheet.waits === app.id;
  const refused = app.saved.includes(ACCESS_TOKEN);
  const other = (label, on) => { const link = linkButton(label, () => { appsSheet.key = on; renderApps(); }); link.dataset.key = "app-other-way"; return link; };
  if (waits) {
    return element("section", { className: "app-ask", ariaLabel: "Sign in" }, element("h3", {}, "Finish the sign-in in your browser"),
      element("p", { className: "app-wait", role: "status" }, element("span", { className: "app-spin", ariaHidden: "true" }), `Crewdy waits for ${app.name}. This window changes by itself when you are done.`),
      element("div", { className: "buttons" }, appsButton("Cancel", () => stopSignIn(app)), busyButton("sign-in", "Open the page again", "Opening…", () => signIn(app))));
  }
  const problem = app.problem ? problemLine(app.problem) : "";
  if (appsSheet.key || refused) {
    return element("section", { className: "app-ask", ariaLabel: "Access token" }, element("h3", {}, `Connect ${app.name} with an access token`), problem,
      element("p", {}, "Make a token on the settings page of your account there, and paste it here."), keyForm(app, [ACCESS_TOKEN], "Save and connect"), refused ? "" : other("Sign in with the browser", false));
  }
  return element("section", { className: "app-ask", ariaLabel: "Sign in" }, element("h3", {}, `Sign in to ${app.name}`), problem,
    element("p", {}, `Your browser opens the sign-in page that ${app.name} names. You type your password there and not in Crewdy.`),
    element("div", { className: "buttons" }, other("Use an access token", true), busyButton("sign-in", "Sign in", "Opening your browser…", () => signIn(app), "default")));
}

const failedPanel = (app) => element("section", { className: "app-ask", ariaLabel: "Problem" }, element("h3", {}, `${app.name} did not connect`), problemLine(app.problem || "The app gave no reason"),
  exactPlace(app.local ? "The exact command" : "The exact address", app.place), folderLine(app),
  element("div", { className: "buttons" }, busyButton("connect", "Try again", "Connecting…", () => connectWith("reconnect_app", { app: app.id }), "default")));

const APP_PANELS = { approve: approvePanel, secrets: keysPanel, sign_in: signInPanel, failed: failedPanel };

function appSwitch(key, label, on, change) {
  const input = element("input", { type: "checkbox", role: "switch", className: "switch", checked: on, ariaLabel: label, dataset: { key } });
  input.addEventListener("change", () => change(input.checked));
  return input;
}

const toolsOn = (app, bot) => app.tools.filter((tool) => tool.class && !tool.off_for.includes(bot)).length;

function appBots(app) {
  const set = (bot) => async (on) => {
    const done = on ? `${bot.name} can use ${app.name}.` : `${bot.name} cannot use ${app.name} any more.`;
    // After an error the switch goes back.
    if (await runApps(`bot-${bot.id}`, "set_app_bot", { app: app.id, bot: bot.id, on }, done) === undefined) { drawn.delete(appsSheet.body); renderApps(); }
  };
  return [appSection("Bots that can use it"), view.bots.length ? element("div", { className: "card app-lines" }, ...view.bots.map((bot) => {
    const on = app.bots.includes(bot.id);
    return element("label", { className: "app-line" }, avatar(bot, "small"), element("span", { className: "app-name grow" }, bot.name),
      element("span", { className: "muted" }, on && app.tools.length ? `${toolsOn(app, bot.id)} of ${app.tools.length} tools` : ""), appSwitch(`bot-${bot.id}`, `${bot.name} can use ${app.name}`, on, set(bot)));
  })) : element("p", { className: "muted" }, "Add a bot first. Then you can give it this app.")];
}

const ALWAYS_WHY = { delete: "It deletes something", message: "It sends something to other people", money: "It moves money", password: "It uses a password or a key", change: "It can run or change something" };

// `twin` is true when another tool of the app has the same words, so the real name tells them apart.
function appToolRow(app, tool, bot, twin) {
  const words = appToolLabel(tool.name);
  const label = twin ? `${words} (${tool.name})` : words;
  const fresh = !tool.class;
  const choices = [...(fresh ? [["", "Off until you choose"]] : []), ["write", "Ask each time"], ...(tool.always ? [] : [["read", "Never ask"]])];
  const classed = popup(`What ${label} may do`, choices, tool.class, async (level) => {
    if (!level) return;
    const unsure = tool.says_read ? "" : ` ${app.name} does not mark this tool as read-only, so choose Ask each time when you are not sure.`;
    const done = level === "read" ? `${label} runs with no question now.${unsure}` : `${label} asks you each time.`;
    if (await runApps(`class-${tool.name}`, "set_tool_class", { app: app.id, tool: tool.name, class: level }, done) === undefined) { drawn.delete(appsSheet.body); renderApps(); }
  });
  classed.dataset.key = `class-${tool.name}`;
  const set = async (on) => {
    const done = await runApps(`tool-${tool.name}`, "set_bot_tool", { app: app.id, tool: tool.name, bot: bot.id, on });
    if (done === undefined) { drawn.delete(appsSheet.body); renderApps(); }
  };
  const shown = appsSheet.shown.has(tool.name);
  const more = linkButton(shown ? "Show less" : "Show all", () => { if (shown) appsSheet.shown.delete(tool.name); else appsSheet.shown.add(tool.name); renderApps(); }, `${shown ? "Show less" : "Show all"} about ${label}`);
  Object.assign(more, { className: "link-button app-more", ariaExpanded: String(shown) });
  more.dataset.key = `about-${tool.name}`;
  const hint = tool.always ? `${ALWAYS_WHY[tool.always]}, so Crewdy always asks you.` : tool.says_read && tool.class !== "read" ? "The app says that it only reads." : "";
  return element("div", { className: `app-tool${fresh ? " is-new" : ""}`, role: "group", ariaLabel: label },
    element("div", { className: "app-text" }, element("p", { className: "app-name", title: tool.name }, words, twin ? element("code", { className: "app-real" }, tool.name) : "", fresh ? element("span", { className: "app-new" }, "New") : ""),
      ...(tool.description ? [element("p", { className: `muted${shown ? " app-whole" : " clamp"}` }, tool.description), more] : []), hint ? element("p", { className: "app-hint" }, hint) : ""),
    tool.always && !fresh ? element("span", { className: "muted app-always" }, "Always asks") : classed,
    bot ? (fresh ? element("span", { className: "app-no-switch" }) : appSwitch(`tool-${tool.name}`, `${bot.name} can use ${label}`, !tool.off_for.includes(bot.id), set)) : "");
}

function appTools(app) {
  if (!app.tools.length) return app.state === "connected" ? [appSection("Tools"), element("p", { className: "muted" }, "This app has no tools.")] : [];
  const users = app.bots.map(botOf).filter(Boolean);
  const bot = users.find((item) => item.id === appsSheet.bot) ?? users[0];
  const pick = users.length > 1 ? popup("Show the switches of", users.map((item) => [item.id, item.name]), bot.id, (id) => { appsSheet.bot = id; renderApps(); }) : "";
  if (pick) pick.dataset.key = "tools-of";
  const fresh = app.tools.filter((tool) => !tool.class);
  const labels = app.tools.map((tool) => appToolLabel(tool.name));
  const twin = (tool) => labels.filter((label) => label === appToolLabel(tool.name)).length > 1;
  return [appSection("Tools", pick),
    fresh.length ? element("p", { className: "problem" }, icon("alert"), element("span", {}, `${app.name} has ${fresh.length === 1 ? "a new tool" : `${fresh.length} new tools`}. No bot can use ${fresh.length === 1 ? "it" : "them"} until you choose.`)) : "",
    bot ? "" : element("p", { className: "muted" }, "Choose a bot above to turn its tools on or off."),
    element("div", { className: "card app-lines" }, element("div", { className: "app-heads" }, element("span", {}, "For all bots"), bot ? element("span", { title: bot.name }, `For ${bot.name}`) : ""), ...[...fresh, ...app.tools.filter((tool) => tool.class)].map((tool) => appToolRow(app, tool, bot, twin(tool))))];
}

function appKeys(app) {
  const extra = app.saved.filter((name) => !app.secrets.includes(name));
  const names = [...app.secrets, ...extra];
  if (!names.length || app.state === "secrets" || (app.state === "sign_in" && app.saved.includes(ACCESS_TOKEN))) return [];
  const remove = async (name) => {
    if (await confirmSheet(`Remove ${name}?`, `${app.name} stops until you type a new one.`, "Remove")) await connectWith("set_app_secret", { app: app.id, name, value: "" }, `remove-${name}`);
  };
  const lines = names.map((name) => element("div", { className: "app-line" }, element("span", { className: "app-name grow" }, name), element("span", { className: "muted" }, "Saved"),
    linkButton("Remove…", () => remove(name), `Remove ${name}`)));
  const change = linkButton("Change…", () => { appsSheet.key = true; renderApps(); appsSheet.body.querySelector('[data-key^="key-"]')?.focus(); }, "Change the keys");
  return [appSection(names.length > 1 ? "Keys" : "Key", appsSheet.key ? "" : change), element("div", { className: "card app-lines" }, ...lines), appsSheet.key ? keyForm(app, names, "Save") : ""];
}

async function removeApp(app) {
  const users = appUsers(app);
  if (!await confirmSheet(`Remove ${app.name}?`, `Crewdy deletes the connection with its keys and its sign-in from this computer.${users ? ` ${users} cannot use it any more.` : ""} What you keep in ${app.name} itself stays.`, "Remove")) return;
  if (await runApps("remove", "remove_connection", { app: app.id }) === undefined) return;
  appsSheet.back = appsSheet.back.filter((place) => place.id !== app.id);
  if (appsSheet.back.length) drawApps(appsSheet.back.pop()); else drawApps({ view: "home", id: "" });
  appsStatus(`${app.name} is removed.`);
}

const appSource = (app) => (!app.source ? "You added it" : SETUP_AGENTS.includes(app.source) ? `From your ${app.source} setup` : `App source: ${app.source}`);

function appParts(app) {
  const ready = app.state === "connected";
  const again = ready ? busyButton("connect", "Check again", "Checking…", () => connectWith("reconnect_app", { app: app.id })) : "";
  return [
    appsHead(app.name, appTile(app, "large"), appChip(app)),
    app.description ? element("p", { className: "app-lead" }, app.description) : "",
    appsSheet.setupOff ? element("div", { className: "banner" }, icon("alert"), element("p", {}, "No bot can use this app now, because Apps is off in Your setup."), appsButton("Open Your setup", openYourSetup)) : "",
    APP_PANELS[app.state]?.(app) ?? "",
    ...(ready || app.bots.length ? [...appBots(app), ...appTools(app)] : []),
    ...appKeys(app),
    element("footer", { className: "app-foot" },
      element("p", { className: "muted" }, `${appSource(app)}. ${app.local ? "It runs on this computer" : "Crewdy contacts"}: `, element("code", {}, app.place)),
      element("div", { className: "buttons left" }, again, appsButton(`Remove ${app.name}…`, () => removeApp(app), "danger-text")))];
}

// Add an app by its address or its command.
const isAddress = (place) => /^https?:\/\//.test(place.trim());
const ADDRESS_HINT = "An address starts with https://. A command starts a program on this computer, such as npx or node.";

function placeHint(place) {
  if (!place.trim()) return ADDRESS_HINT;
  return isAddress(place) ? `Crewdy contacts ${hostOf(place.trim())} when you click Connect.` : "This is a program for this computer. Crewdy shows it to you again and asks before the first start.";
}

function appsForm(key, label, busyLabel, fields, submit) {
  const form = element("form", { className: "app-form", noValidate: true }, ...fields,
    element("div", { className: "buttons" }, appsButton("Cancel", () => { appsSheet.drafts = {}; backApps(); }), busyButton(key, label, busyLabel, null, "default")));
  form.addEventListener("submit", (event) => { event.preventDefault(); if (!appsSheet.busy.has(key)) submit(); });
  return form;
}

const needsBox = (key, text) => { appsStatus(text, "no"); appsSheet.body.querySelector(`[data-key="${key}"]`)?.focus(); };

function addParts() {
  const hint = element("p", { className: "muted", id: "app-place-hint" }, placeHint(appsSheet.drafts.place ?? ""));
  const place = draftBox("place", { type: "text", placeholder: "https://mcp.example.com/mcp" });
  place.setAttribute("aria-describedby", hint.id);
  place.addEventListener("input", () => { hint.textContent = placeHint(place.value); });
  const submit = async () => {
    const { name = "", place: where = "", keys = "" } = appsSheet.drafts;
    if (!name.trim()) return needsBox("name", "Type a name");
    if (!where.trim()) return needsBox("place", "Type a web address or a command");
    const app = await runApps("add", "add_connection", { name: name.trim(), place: where.trim(), secrets: keys.split(/[\s,]+/).filter(Boolean) });
    if (!app || appsSheet.view !== "add") return;
    drawApps({ view: "app", id: app.id, bot: "", setupOff: false, drafts: {} });
    if (app.state === "connected") appsStatus(connectedText(app), "ok");
  };
  return [appsHead("Add an app"),
    element("p", { className: "muted" }, "Many services have an address for agents. Look for “MCP server” in their help."),
    appsForm("add", "Connect", "Connecting…", [
      element("label", { className: "field" }, element("span", {}, "Name"), draftBox("name", { type: "text", maxLength: 60, placeholder: "For example, Calendar" })),
      element("label", { className: "field" }, element("span", {}, "Web address or command"), place), hint,
      element("label", { className: "field" }, element("span", {}, "Names of the keys that it needs, if any"), draftBox("keys", { type: "text", placeholder: "For example, API_KEY" })),
      element("p", { className: "muted" }, "Type only the names here. Crewdy asks for the values in the next step and keeps them secret.")], submit)];
}

function sourceParts() {
  const submit = async () => {
    const place = (appsSheet.drafts.source ?? "").trim();
    if (!place) return needsBox("source", "Type a folder or a git address");
    if (await runApps("source", "add_app_source", { place }) === undefined || appsSheet.view !== "source") return;
    const added = appsNow().sources.at(-1);
    const count = appsNow().catalog.filter((card) => card.source === added?.id).length;
    drawApps({ view: "home", back: [], tag: "", query: "", drafts: {} });
    appsStatus(count ? `Crewdy found ${count === 1 ? "1 app" : `${count} apps`}.` : "Crewdy found no app in this source. An app is a folder with a plugin.json file.", count ? "ok" : "no");
  };
  return [appsHead("Add an app source"),
    element("p", { className: "muted" }, "An app source is a folder or a git repository with one or more apps. Crewdy only reads the list. No app runs or connects before you say yes."),
    appsForm("source", "Add", "Getting the apps…", [
      element("label", { className: "field" }, element("span", {}, "Folder or git address"), draftBox("source", { type: "text", placeholder: "~/my-apps or https://github.com/name/apps" }))], submit)];
}

// The apps of one bot, in its details.
function appsGroup(assistant) {
  const { connected } = appsNow();
  const mine = connected.filter((app) => app.bots.includes(assistant.id));
  const waits = mine.some((app) => app.state !== "connected");
  const line = (app) => {
    const open = element("button", { type: "button", className: "line-button", dataset: { key: `bot-app-${app.id}` } }, appTile(app, "small"), element("span", { className: "label" }, app.name),
      app.state === "connected" ? "" : element("span", { className: `app-state ${appState(app)[1]}` }, appState(app)[0]));
    open.addEventListener("click", () => showApp(app.id, assistant.id));
    const set = (on) => runCommand("set_app_bot", { app: app.id, bot: assistant.id, on }).then(loadApps);
    return element("div", { className: "bot-app" }, open, appSwitch(`bot-app-on-${app.id}`, `${assistant.name} can use ${app.name}`, app.bots.includes(assistant.id), set));
  };
  return group("apps", "Apps", !waits, waits ? "" : String(mine.length),
    connected.length ? element("div", { className: "card lines" }, ...connected.map(line)) : element("p", { className: "muted note" }, `No apps yet. An app gives ${assistant.name} tools, such as your calendar or your notes.`),
    linkButton("Connect apps…", () => openApps()));
}

// The apps, the outside agents, and the setup in Settings.
const paneDrawn = { section: "", signature: "" };

// Draws an open pane again only when its data changed, so an open list keeps its place.
function renderAppPanes() {
  const { section, dialog } = settingsSheet;
  // A skill of an app has a link to the app.
  if (!dialog.open || !(APPS_PANES[section] || section === "Skills") || !view) return;
  const signature = JSON.stringify([["list_apps", "list_outside_agents", "scan_existing_setup"].map((command) => lists.get(listName(command, ""))?.json), [...appsSheet.busy], view.bots.map((bot) => [bot.id, bot.name, bot.avatar])]);
  if (paneDrawn.section === section && paneDrawn.signature === signature) return;
  Object.assign(paneDrawn, { section, signature });
  renderSettings();
}

const loadPane = (command) => () => loadList(command, "", {}).then(renderAppPanes);

async function runPane(command, args, reload) {
  try { await invoke(command, args); settingsStatus(""); } catch (error) { settingsStatus(appProblem(String(error)), "no"); }
  await reload();
  renderSettings();
}

function appsPane() {
  const { connected, catalog, sources } = appsNow();
  const open = action("Connect apps…", () => openApps());
  open.dataset.key = "connect-apps";
  const remove = async (source) => {
    const ours = connected.filter((app) => app.local && app.source.startsWith(source.place) && isAddress(source.place)).map((app) => app.name);
    const more = ours.length ? ` It also removes ${ours.join(", ")}, because ${ours.length > 1 ? "their programs are" : "its program is"} part of this source.` : " Apps that you connected stay.";
    if (!await confirmSheet("Remove this app source?", `Its apps do not show in Connect apps any more.${more}`, "Remove")) return;
    await runPane("remove_app_source", { id: source.id }, loadApps);
    document.querySelector('[data-key="add-source"]')?.focus();
  };
  const line = (source) => {
    const amount = catalog.filter((card) => card.source === source.id).length;
    return element("div", { className: "app-source", dataset: { key: `source-${source.id}` } },
      element("div", { className: "app-text" }, element("p", { className: "app-name" }, source.place),
        source.problem ? element("p", { className: "problem" }, icon("alert"), element("span", {}, `Crewdy could not update it: ${appProblem(source.problem)}`)) : "",
        element("p", { className: "muted" }, [amount === 1 ? "1 app" : `${amount} apps`, source.commit ? `version ${source.commit.slice(0, 7)}` : ""].filter(Boolean).join(" · "))),
      linkButton("Remove…", () => remove(source), `Remove ${source.place}`));
  };
  const add = action("Add…", () => openApps("source"));
  Object.assign(add.dataset, { key: "add-source" });
  add.ariaLabel = "Add an app source";
  const refresh = busyButton("refresh", "Update", "Updating…", async () => {
    if (await runApps("refresh", "refresh_app_sources", {}) !== undefined) settingsStatus("The app sources are up to date. An app that changed asks you again before it runs.", "ok");
    else settingsStatus(appsSheet.line.textContent, "no");
  });
  return [
    setting("Your apps", open, "Apps give your bots tools, such as your calendar or your notes. Each bot uses only the apps that you choose for it."),
    element("div", { className: "app-pane-rows" }, ...(connected.length ? connected.map(connectedRow) : [element("p", { className: "muted app-pane-none" }, listOf("list_apps", "") ? "No apps yet" : "Loading…")])),
    setting("App sources", element("span", { className: "app-pair" }, sources.some((source) => isAddress(source.place)) ? refresh : "", add), "Folders and git repositories with apps. “Connect apps” shows what is in them."),
    ...sources.map(line)];
}

// Outside agents: programs such as Claude Code in a terminal that can talk to the bots.
const OUTSIDE_LEVELS = [["read", "Can only look", "It sees the names of the bots and whether they work now."], ["ask", "Can give tasks", "A bot does the work and answers. Each risky step still asks you."]];
const loadOutside = loadPane("list_outside_agents");

function outsideRow(agent) {
  const names = agent.bots.map(botOf).filter(Boolean).map((bot) => bot.name);
  const reach = names.length ? names.join(", ") : "no bot";
  const about = agent.on === false ? "Off, so it reaches nothing" : agent.level === "ask" ? `Can give tasks to ${reach}` : `Can only look at ${reach}`;
  const set = (on) => runPane("set_outside_agent", { id: agent.id, level: agent.level, bots: agent.bots, on }, loadOutside);
  const remove = async () => {
    if (!await confirmSheet(`Remove ${agent.name}?`, "Its secret stops at once, so it cannot reach your bots any more. To use it again, you add it again.", "Remove")) return;
    await runPane("remove_outside_agent", { id: agent.id }, loadOutside);
    document.querySelector('[data-key="add-outside"]')?.focus();
  };
  return element("div", { className: `skill${agent.on === false ? " is-off" : ""}`, dataset: { key: `outside-${agent.id}` } },
    element("div", { className: "item-head" }, element("p", { className: "item-name" }, agent.name), appSwitch("on", `${agent.name} can reach your bots`, agent.on !== false, set)),
    element("p", {}, about),
    element("p", { className: "muted" }, agent.used ? `Last use: ${timeLabel(agent.used)}` : "Not used yet"),
    element("div", { className: "item-acts" }, linkButton("Change…", () => openOutside(agent), `Change ${agent.name}`), linkButton("Remove…", remove, `Remove ${agent.name}`)));
}

function outsidePane() {
  const list = listOf("list_outside_agents", "");
  const add = action("Add…", () => openOutside(null));
  add.ariaLabel = "Add an outside agent";
  add.dataset.key = "add-outside";
  return [
    setting("Agents on this computer", add, "Let another agent on this computer, such as Claude Code in a terminal, talk to your bots. It reaches only the bots that you choose."),
    ...(list?.length ? list.map(outsideRow) : [element("p", { className: "muted log-empty" }, list ? "No outside agents yet" : "Loading…")]),
    element("p", { className: "setting muted" }, "What an outside agent asks never counts as your word. Approvals still come to you, and the activity log shows each call.")];
}

const outsideSheet = { dialog: document.getElementById("outside"), body: document.getElementById("outside-body"), agent: null, name: "", level: "read", bots: [], made: null, copied: false, copying: null, error: "" };

function openOutside(agent) {
  Object.assign(outsideSheet, { agent, name: agent?.name ?? "", level: agent?.level ?? "read", bots: agent ? agent.bots.filter(botOf) : [], made: null, copied: false, copying: null, error: "" });
  drawOutside();
  outsideSheet.dialog.showModal();
  outsideSheet.body.querySelector(agent ? "[data-key^=level-]:checked" : "[data-key=outside-name]").focus();
}

const drawOutside = () => keepFocus(outsideSheet.body, () => outsideSheet.body.replaceChildren(...(outsideSheet.made ? secretParts() : outsideParts())));

function outsideParts() {
  const { agent, level, bots, error } = outsideSheet;
  const name = element("input", { type: "text", maxLength: 40, autocomplete: "off", spellcheck: false, value: outsideSheet.name, dataset: { key: "outside-name" } });
  name.addEventListener("input", () => { outsideSheet.name = name.value; });
  const idea = (text) => {
    const button = element("button", { type: "button", className: "idea" }, text);
    button.addEventListener("click", () => { name.value = outsideSheet.name = text; });
    return button;
  };
  const kind = ([value, label, about]) => {
    const input = element("input", { type: "radio", name: "outside-level", value, checked: value === level, dataset: { key: `level-${value}` } });
    input.addEventListener("change", () => { outsideSheet.level = value; });
    return element("label", { className: "agent" }, input, element("span", { className: "agent-name" }, label), element("span", {}), element("span", { className: "agent-fix muted" }, about));
  };
  const pick = (bot) => {
    const input = element("input", { type: "checkbox", checked: bots.includes(bot.id), dataset: { key: `reach-${bot.id}` } });
    input.addEventListener("change", () => { outsideSheet.bots = input.checked ? [...outsideSheet.bots, bot.id] : outsideSheet.bots.filter((id) => id !== bot.id); });
    return element("label", { className: "pick" }, input, avatar(bot, "small"), element("span", { className: "label" }, bot.name), element("span", { className: "muted" }, bot.role));
  };
  return [
    element("h2", { id: "outside-title" }, agent ? `Change ${agent.name}` : "Add an outside agent"),
    ...(agent ? [] : [element("label", { className: "field" }, element("span", {}, "Name"), name), element("div", { className: "name-ideas start", role: "group", ariaLabel: "Name ideas" }, ...SETUP_AGENTS.map(idea))]),
    element("div", { className: "field" }, element("span", {}, "What it can do"), element("div", { className: "card agents", role: "radiogroup", ariaLabel: "What it can do" }, ...OUTSIDE_LEVELS.map(kind))),
    element("div", { className: "field" }, element("span", {}, "Bots that it reaches"), element("div", { className: "picks", role: "group", ariaLabel: "Bots that it reaches" }, ...view.bots.map(pick))),
    error ? element("p", { className: "field-error", role: "alert" }, error) : "",
    element("div", { className: "buttons" }, action("Cancel", () => outsideSheet.dialog.close()), element("button", { type: "submit", className: "push default", dataset: { key: "outside-save" } }, agent ? "Save" : "Add"))];
}

// The secret is here only once, so the sheet does not close by accident before a copy.
function secretParts() {
  const { made, name } = outsideSheet;
  const line = (label, about, text, key) => {
    const copy = action("Copy", async () => {
      outsideSheet.copying = copyText(text);
      if (!await outsideSheet.copying) { copy.textContent = "Not copied"; return; }
      outsideSheet.copied = true;
      copy.textContent = "Copied";
      setTimeout(() => { copy.textContent = "Copy"; }, 1500);
    });
    Object.assign(copy, { ariaLabel: `Copy for ${label}` });
    copy.dataset.key = key;
    return element("section", { className: "outside-line-box" }, element("div", { className: "app-section" }, element("h3", {}, label), copy), element("p", { className: "muted" }, about), exactPlace(label, text));
  };
  const ready = [line("Claude Code", "Run this once in a terminal:", made.claude, "copy-claude"), line("Codex", "Run this once in a terminal:", made.codex, "copy-codex")];
  return [
    element("h2", { id: "outside-title", tabIndex: -1 }, `${name} is added`),
    element("p", {}, "Copy the line for your agent now. It has a secret in it that Crewdy shows only this one time."),
    ...(/codex/i.test(name) ? ready.reverse() : ready),
    line("Another agent", "Only the secret:", made.token, "copy-secret"),
    element("p", { className: "muted" }, "Keep Crewdy open while the agent talks to your bots."),
    element("div", { className: "buttons" }, element("button", { type: "submit", className: "push default", dataset: { key: "outside-done" } }, "Done"))];
}

async function closeOutside() {
  // A click on Done can come before the answer to a click on Copy.
  await outsideSheet.copying;
  if (outsideSheet.made && !outsideSheet.copied && !await confirmSheet("Close with no copy?", "Crewdy cannot show the secret again. You can remove this agent and add it again.", "Close")) return;
  outsideSheet.made = null;
  outsideSheet.body.replaceChildren();
  outsideSheet.dialog.close();
}

document.getElementById("outside-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const { agent, level, bots, made } = outsideSheet;
  if (made) return closeOutside();
  const name = outsideSheet.name.trim();
  const fail = (text, key) => { outsideSheet.error = text; drawOutside(); outsideSheet.body.querySelector(`[data-key^="${key}"]`)?.focus(); };
  if (!name) return fail("Type a name", "outside-name");
  if (!bots.length) return fail(view.bots.length ? "Choose one bot or more" : "Add a bot first", "reach-");
  try {
    if (agent) await invoke("set_outside_agent", { id: agent.id, level, bots, on: agent.on !== false });
    else outsideSheet.made = await invoke("add_outside_agent", { name, level, bots });
  } catch (error) {
    return fail(String(error), agent ? "outside-save" : "outside-name");
  }
  await loadOutside();
  if (agent) { outsideSheet.dialog.close(); return document.querySelector(`[data-key="outside-${agent.id}"] .link-button`)?.focus(); }
  drawOutside();
  outsideSheet.body.querySelector("h2").focus();
});
outsideSheet.dialog.addEventListener("keydown", (event) => { if (event.key === "Escape" && !event.isComposing) { event.preventDefault(); closeOutside(); } });

// Your setup: what the person has already in Claude Code and Codex.
const SETUP_KINDS = [
  ["skill", "setup_skills", "Skills", "Instructions that you run by name.", "Crewdy found no skills of Claude Code or Codex."],
  ["memory", "setup_memory", "Memory files", "Notes about you and how you work, such as CLAUDE.md and AGENTS.md.", "Crewdy found no memory files of Claude Code or Codex."],
  ["server", "setup_servers", "Apps", "Apps that you connected in Claude Code or Codex. Crewdy copies no keys, so an app can ask for its key or a sign-in again.", "Crewdy found no apps of Claude Code or Codex."],
];
const openSetupItems = new Set();
const loadYourSetup = loadPane("scan_existing_setup");

function setupItem(item) {
  const on = item.bots.length > 0;
  const open = openSetupItems.has(item.key);
  const app = item.app ? appOf(item.app) : undefined;
  const save = async (bots) => {
    await runPane("set_existing_setup", { key: item.key, bots }, () => Promise.all([loadYourSetup(), loadApps(), lists.has(listName("list_skills", "")) && loadList("list_skills", "", {})]));
  };
  const flip = appSwitch("on", `Use ${item.name} from ${item.agent}`, on || open, (now) => {
    if (now) openSetupItems.add(item.key); else openSetupItems.delete(item.key);
    if (!now && on) return save([]);
    renderSettings();
  });
  flip.disabled = item.problem !== "";
  const picks = () => element("div", { className: "picks", role: "group", ariaLabel: `Bots that can use ${item.name}` }, ...view.bots.map((bot) => {
    const input = element("input", { type: "checkbox", checked: item.bots.includes(bot.id), dataset: { key: `for-${bot.id}` } });
    input.addEventListener("change", () => { openSetupItems.add(item.key); save(input.checked ? [...item.bots, bot.id] : item.bots.filter((id) => id !== bot.id)); });
    return element("label", { className: "pick" }, input, avatar(bot, "small"), element("span", { className: "label" }, bot.name));
  }));
  // Before the first yes, the person sees what the yes starts.
  const first = item.kind === "server" && !app ? [element("p", {}, isAddress(item.place ?? "") ? "When you choose a bot, Crewdy contacts:" : "Crewdy asks you again before it starts this program:"),
    item.place ? exactPlace("The exact address or command", item.place) : ""] : [];
  const state = app && app.state !== "connected" ? appsButton(`${appState(app)[0]}…`, () => showApp(app.id), "", "fix") : app ? linkButton("Choose its tools", () => showApp(app.id), `Choose the tools of ${item.name}`) : "";
  return element("div", { className: `setup-item${on ? "" : " is-off"}`, dataset: { key: `setup-${item.key}` } },
    element("div", { className: "item-head" }, element("div", { className: "app-text" }, element("p", { className: "app-name" }, item.name),
      element("p", { className: "muted one-line", title: item.path }, `${item.agent} · ${item.path}`)), flip),
    item.problem ? element("p", { className: "app-hint no" }, item.problem) : "",
    on || open ? element("div", { className: "setup-pick" }, ...first, element("p", { className: "muted" }, "Bots that can use it"), picks(), state) : "");
}

function setupPane() {
  const items = listOf("scan_existing_setup", "") ?? [];
  const part = ([kind, key, label, about, none]) => {
    const on = Boolean(settingsSheet.values[key]);
    const flip = appSwitch(`kind-${kind}`, label, on, async (now) => {
      await saveSettings({ [key]: now });
      await loadYourSetup();
      renderSettings();
    });
    const mine = items.filter((item) => item.kind === kind);
    return [element("label", { className: "setting" }, element("span", { className: "text" }, element("p", {}, label), element("p", { className: "muted" }, about)), flip),
      ...(on ? mine.map(setupItem) : []), on && !mine.length ? element("p", { className: "setting muted" }, none) : ""];
  };
  return [element("p", { className: "setting muted" }, "Your bots can use what you set up in Claude Code and Codex on this computer. All of it is off at first. Turn on a kind, then choose the bots for each item. Crewdy only reads these files and never changes them."),
    ...SETUP_KINDS.flatMap(part)];
}

// A skill that an app or another agent brings. The person changes it where it comes from.
function sourcedSkill(skill) {
  const app = appsNow().connected.find((item) => item.name === skill.source);
  const fromSetup = SETUP_AGENTS.includes(skill.source) || skill.source === "Shared";
  return element("div", { className: "skill", dataset: { key: `skill-${skill.name}` } },
    element("div", { className: "item-head" }, element("p", { className: "item-name" }, `/${skill.name}`), element("span", { className: "muted" }, fromSetup ? "From your setup" : `From ${skill.source}`)),
    skill.description ? element("p", {}, skill.description) : "",
    element("p", { className: "muted" }, botsOf(skill)),
    element("div", { className: "item-acts" }, fromSetup ? linkButton("Open Your setup", () => openSettings("Your setup"), `Open Your setup for ${skill.name}`) : app ? linkButton(`Open ${app.name}`, () => showApp(app.id), `Open ${app.name} for ${skill.name}`) : ""));
}

const APPS_PANES = {
  Apps: { body: appsPane, load: () => loadApps() },
  "Outside agents": { body: outsidePane, load: loadOutside },
  "Your setup": { body: setupPane, load: () => Promise.all([loadYourSetup(), loadApps()]) },
};
