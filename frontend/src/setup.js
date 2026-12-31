// What the person sets up once: what bots can reach, the checks, the usage, and the voice extras. The shared helpers are
// in app.js, which loads last. So only the functions here use app.js.

const SETUP_PANES = {
  Access: { body: () => accessSection(), load: () => loadAccess("") },
  Usage: { body: () => usageSection(), load: () => loadUsage() },
};

const settingsShows = (pane) => settingsSheet.dialog.open && settingsSheet.section === pane;
const announceLine = (text) => { document.getElementById("announcer").textContent = text; };

// What the commands of a bot can reach. The ID "" is the choice for all bots.
const ACCESS_LEVELS = [
  ["strict", "Strict", "Commands work in the bot's own folder and in the folders that you add. They cannot read the rest of your home folder or reach the web."],
  ["standard", "Standard", "The same as Strict, and commands can also reach the web sites on your list."],
  ["open", "Open", "Commands can also read your home folder and reach every web site. Common places for keys, such as .ssh, stay closed."],
];
const levelName = (preset) => ACCESS_LEVELS.find(([id]) => id === preset)?.[1] ?? "…";
const FOLDER_CHOICES = [["read", "Can read"], ["write", "Can read and change"]];
// Antigravity has a sandbox with no settings, so the levels do nothing there.
const hasOwnLimits = (assistant) => assistant.harness === "antigravity";
// The web tools of these agents work outside the limits for commands.
const WEB_TOOLS = {
  claude: "Claude Code can search the web with its own tool",
  codex: "Codex can search the web with its own tool",
};

const access = {
  // The text in the two boxes, and what is wrong with it, by the ID of the bot.
  drafts: new Map(),
  problems: new Map(),
  tests: new Map(),
  asked: new Set(),
  // How many changes are not saved yet. Each one waits for the one before it.
  saving: 0,
  last: Promise.resolve(),
};
const accessOf = (id) => listOf("sandbox", id);
const draftOf = (id) => {
  if (!access.drafts.has(id)) access.drafts.set(id, { site: "", folder: "" });
  return access.drafts.get(id);
};

function drawAccess() {
  redraw();
  if (settingsShows("Access")) renderSettings();
}

async function loadAccess(id) {
  access.asked.add(id);
  await loadList("sandbox", id, { bot: id || null });
  if (settingsShows("Access")) renderSettings();
}

// Shows each thing that a change opens. Only a click on Allow gives a yes.
function confirmAccess(id, lines) {
  const dialog = document.getElementById("access-sheet");
  document.getElementById("access-title").textContent = id ? `Let ${nameOf(id)} reach more?` : "Let your bots reach more?";
  document.getElementById("access-lines").replaceChildren(...lines.map((line) => element("li", {}, line)));
  document.getElementById("access-who").textContent = `${id ? "" : "This counts for each bot that has no choice of its own. "}A web page or a file can hold text that tricks a bot, so open only what it needs.`;
  dialog.returnValue = "";
  dialog.showModal();
  return new Promise((resolve) => dialog.addEventListener("close", () => resolve(dialog.returnValue === "ok"), { once: true }));
}

// change makes the new choice from the one that holds when its turn comes. It is null when the bot follows the choice for
// all bots. from is the box that the change came from, if any.
function saveAccess(id, change, from = "") {
  const typed = from && draftOf(id)[from];
  access.saving += 1;
  access.last = access.last.then(() => saveNow(id, change, from, typed));
}

async function saveNow(id, change, from, typed) {
  access.problems.delete(id);
  try {
    const { own, all } = accessOf(id);
    const args = { bot: id || null, sandbox: change && change(own ?? all) };
    const opened = await invoke("set_sandbox", args);
    if (opened.length) {
      if (!await confirmAccess(id, opened)) return;
      await invoke("set_sandbox", { ...args, yes: true });
    }
    if (from && draftOf(id)[from] === typed) draftOf(id)[from] = "";
    access.tests.clear();
    await Promise.all([refresh(), ...[...access.asked].map(loadAccess)]);
    // The other settings save all values at once, so they must not bring the old choice back.
    if (settingsSheet.values) settingsSheet.values.sandbox = accessOf("")?.all ?? settingsSheet.values.sandbox;
  } catch (error) {
    access.problems.set(id, { from, text: String(error) });
  } finally {
    access.saving -= 1;
    drawAccess();
  }
}

function accessProblem(id, from) {
  const problem = access.problems.get(id);
  return problem?.from === from ? element("p", { className: "field-error", role: "alert" }, problem.text) : "";
}

// A box with an Add button. Return adds too, and must not close the Settings.
function addLine(id, name, label, placeholder, add) {
  const draft = draftOf(id);
  const box = element("input", { type: "text", value: draft[name], placeholder, ariaLabel: label, maxLength: 1000, autocomplete: "off", spellcheck: false, dataset: { key: `access-${name}` } });
  const save = () => (draft[name].trim() ? add(draft[name].trim()) : document.querySelector(`[data-access="${id}"] [data-key="access-${name}"]`)?.focus());
  box.addEventListener("input", () => { draft[name] = box.value; });
  box.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" || event.isComposing) return;
    event.preventDefault();
    save();
  });
  const button = element("button", { type: "button", className: "push", ariaLabel: label, dataset: { key: `access-${name}-add` } }, "Add");
  button.addEventListener("click", save);
  return element("div", {}, element("div", { className: "access-add" }, box, button), accessProblem(id, name));
}

function removeButton(label, run) {
  const button = element("button", { type: "button", className: "chip-remove", title: "Remove", ariaLabel: `Remove ${label}`, dataset: { key: `remove-${label}` } }, "×");
  button.addEventListener("click", run);
  return button;
}

function siteList(id, sandbox) {
  const save = (change, from) => saveAccess(id, (now) => ({ ...now, sites: change(now.sites) }), from);
  return [
    element("p", { className: "access-head" }, "Web sites for commands"),
    element("div", { className: "access-sites", role: "group", ariaLabel: "Web sites for commands" }, ...(sandbox.sites.length
      ? sandbox.sites.map((site) => element("span", { className: "chip" }, element("span", { className: "chip-name", title: site }, site), removeButton(site, () => save((sites) => sites.filter((other) => other !== site)))))
      : [element("span", { className: "muted" }, "No web sites, so commands reach none")])),
    addLine(id, "site", "Add a web site", "example.com or *.example.com", (site) => save((sites) => [...sites, site], "site"))];
}

function folderList(id, sandbox) {
  const save = (change, from) => saveAccess(id, (now) => ({ ...now, folders: change(now.folders) }), from);
  const line = (folder) => element("div", { className: "access-folder", dataset: { key: `folder-${folder.path}` } },
    element("span", { className: "access-path", title: folder.path }, element("bdi", {}, folder.path)),
    popup(`What the bot can do in ${folder.path}`, FOLDER_CHOICES, folder.write ? "write" : "read",
      (value) => save((folders) => folders.map((other) => (other.path === folder.path ? { ...other, write: value === "write" } : other)))),
    removeButton(folder.path, () => save((folders) => folders.filter((other) => other.path !== folder.path))));
  const choose = linkButton("Choose a folder…", async () => {
    try {
      const path = await invoke("pick_folder", {});
      if (path) save((folders) => [...folders, { path, write: false }], "folder");
    } catch (error) {
      access.problems.set(id, { from: "folder", text: String(error) });
      drawAccess();
    }
  });
  return [
    element("div", { className: "access-top" }, element("p", { className: "access-head" }, "Your folders"), choose),
    sandbox.folders.length ? element("div", { className: "access-folders" }, ...sandbox.folders.map(line)) : element("p", { className: "muted" }, "None. A bot works in its own folder."),
    addLine(id, "folder", "Add a folder", "~/Documents/Notes", (path) => save((folders) => [...folders, { path, write: false }], "folder"))];
}

// The levels as radio buttons, then the lists that belong to the chosen level.
function accessEditor(id) {
  const found = accessOf(id);
  if (!found) return [element("p", { className: "muted" }, "Loading…")];
  const { own, all } = found;
  const sandbox = id ? own : all;
  const line = (value, name, text, wanted) => {
    const input = element("input", { type: "radio", name: `access-${id || "all"}`, value, checked: value === (sandbox?.preset ?? "same"), dataset: { key: `access-${value}` } });
    input.addEventListener("change", () => saveAccess(id, wanted));
    return element("label", { className: "access-level" }, input, element("span", {}, name), element("span", { className: "muted" }, text));
  };
  return [
    element("div", { className: "card", role: "radiogroup", ariaLabel: id ? `What ${nameOf(id)} can reach` : "What your bots can reach" },
      id ? line("same", "Same as all bots", `Now ${levelName(all.preset)}. You choose it in Settings, Access.`, null) : "",
      ...ACCESS_LEVELS.map(([preset, name, text]) => line(preset, name, text, (now) => ({ ...now, preset })))),
    accessProblem(id, ""),
    ...(sandbox?.preset === "standard" ? siteList(id, sandbox) : []),
    ...(sandbox ? folderList(id, sandbox) : [])];
}

const TEST_WORDS = { ready: ["As set", "ok"], needs: ["Not as set", "no"], unchecked: ["Not tested", "muted"] };

async function testAccess(id) {
  access.tests.set(id, { running: true });
  redraw();
  const test = {};
  try { test.list = await invoke("test_sandbox", { bot: id }); } catch (error) { test.error = String(error); }
  access.tests.set(id, test);
  const wrong = test.list?.filter((check) => check.status !== "ready").length;
  announceLine(test.error ? `The test of ${nameOf(id)} stopped. ${test.error}` : wrong ? `The test of ${nameOf(id)} is done. ${wrong} of ${test.list.length} do not work as set.` : `The test of ${nameOf(id)} is done. All works as set.`);
  redraw();
}

function testParts(assistant) {
  const test = access.tests.get(assistant.id);
  const button = element("button", { type: "button", className: "push", disabled: Boolean(test?.running), dataset: { key: "access-test" } }, test?.running ? "Testing…" : "Test it");
  button.addEventListener("click", () => testAccess(assistant.id));
  const line = ({ name, status, detail }) => {
    const [text, tone] = TEST_WORDS[status] ?? TEST_WORDS.unchecked;
    return element("div", { className: "access-result" }, element("span", {}, name), element("span", { className: tone }, text), element("span", { className: "muted" }, detail));
  };
  return [
    element("div", { className: "access-act" }, element("p", { className: "muted" }, `${assistant.harness_name} runs 3 short commands, and Crewdy shows what got through. It uses a little of your plan.`), button),
    test?.list ? element("div", { className: "card access-results", role: "group", ariaLabel: "Result of the test" }, ...test.list.map(line)) : "",
    test?.error ? element("p", { className: "problem" }, icon("alert"), test.error) : ""];
}

async function resetFiles(assistant) {
  const { name, id } = assistant;
  const yes = await confirmSheet(`Reset the files of ${name}?`,
    `Crewdy stops the work of ${name} and deletes every file in its own folder. The chat, the pages, and the memories stay, and so do your folders. You cannot undo this.`, "Delete files");
  if (yes && await runCommand("reset_computer", { bot: id })) toast(`${name} starts with an empty folder`);
}

function accessGroup(assistant) {
  const { id, name } = assistant;
  const known = accessOf(id);
  // The view knows only the level. Another level than the one here means that the access changed elsewhere.
  if (!access.asked.has(id) || (known && !access.saving && (known.own ?? known.all).preset !== assistant.sandbox)) loadAccess(id);
  const reset = element("button", { type: "button", className: "push danger-text", dataset: { key: "access-reset" } }, "Reset its files…");
  reset.addEventListener("click", () => resetFiles(assistant));
  const fixed = hasOwnLimits(assistant);
  const outside = [WEB_TOOLS[assistant.harness], "connected apps have their own access"].filter(Boolean).join(", and ");
  const note = fixed
    ? `Antigravity has its own limits, and these levels do not change them. Crewdy asks you before each command that it does not know as safe. The levels count when ${name} runs on Claude Code or Codex.`
    : `When a command or a web page needs more, ${name} asks you first. A change counts from the next prompt.`;
  const box = element("div", { className: "access", dataset: { access: id } },
    element("p", { className: fixed ? "access-note" : "muted" }, note),
    ...accessEditor(id),
    fixed ? "" : element("p", { className: "muted" }, element("strong", {}, "On every level: "), `${outside}.`),
    ...testParts(assistant),
    element("div", { className: "access-act" }, element("p", { className: "muted" }, `Deletes what ${name} made in its own folder.`), reset));
  return group("access", "Configure access", true, fixed ? "Limits of Antigravity" : levelName(assistant.sandbox), box);
}

// Opens the details of a bot at this group.
async function openAccess(id) {
  settingsSheet.dialog.close();
  save("group-access", "open");
  setCollapsed("details", false);
  await openPage(id);
  chooseTab("Profile", false);
  const summary = document.querySelector('[data-group="access"] summary');
  summary?.scrollIntoView({ block: "start" });
  summary?.focus({ preventScroll: true });
}

function accessSection() {
  const bots = view.bots.map((bot) => lineButton(`access-bot-${bot.id}`, avatar(bot, "small"), bot.name, hasOwnLimits(bot) ? "Limits of Antigravity" : levelName(bot.sandbox), () => openAccess(bot.id)));
  return [
    element("div", { className: "access in-settings", dataset: { access: "" } },
      element("p", { className: "muted" }, "What commands can reach when a bot has no choice of its own. When a command needs more, the bot asks you first. A change counts from the next prompt."),
      ...accessEditor("")),
    bots.length ? element("div", { className: "access in-settings" }, element("p", { className: "access-head" }, "Each bot"), element("div", { className: "card lines" }, ...bots)) : "",
    element("p", { className: "setting muted access-notes" }, "These levels are for commands and files. On every level, Claude Code can open web pages and Codex can search the web with their own tools. Connected apps have their own access, and Antigravity has its own limits."),
  ];
}

// The plan of each agent. Each number comes from the agent, and Crewdy adds none.
const usage = { list: null, running: false, error: "" };
const NEARLY_USED = 90;

async function loadUsage() {
  if (usage.running) return;
  Object.assign(usage, { running: true, error: "" });
  if (settingsShows("Usage")) renderSettings();
  try { usage.list = await invoke("usage"); } catch (error) { usage.error = String(error); }
  usage.running = false;
  if (settingsShows("Usage")) renderSettings();
}

function partBar(role, label, part, words) {
  const bar = element("div", { className: "usage-bar", role, ariaLabel: label, ariaValueMin: "0", ariaValueMax: "100", ariaValueNow: String(Math.round(part)), ariaValueText: words }, element("span"));
  bar.firstChild.style.width = `${part}%`;
  return bar;
}

function limitLine(agent, { name, used, resets }) {
  const part = Math.min(100, Math.max(0, used));
  const words = part >= 100 ? "Used up" : `${Math.round(part)}% used`;
  return element("div", { className: `usage-limit${part >= NEARLY_USED ? " is-high" : ""}` },
    element("p", {}, element("span", {}, name), element("span", { className: "usage-used" }, words)), partBar("meter", `${agent}, ${name}`, part, words),
    resets ? element("p", { className: "muted" }, `Starts again ${timeLabel(resets)}`) : "");
}

function usageCard(harness) {
  const { id, name, status, fix, problem } = harness;
  const found = usage.list?.find((item) => item.id === id);
  const bots = view.bots.filter((bot) => bot.harness === id);
  const body = () => {
    if (["signed_out", "missing"].includes(status)) {
      return [element("p", { className: "problem" }, icon("alert"), element("span", {}, `${AGENT_STATUS[status][0]}, so there are no numbers.${problem ? ` ${problem}` : ""}`)), element("p", { className: "muted" }, fix)];
    }
    if (!found) return [element("p", { className: "muted" }, usage.running || status === "unknown" ? "Checking…" : "Not checked")];
    if (found.problem) return [element("p", { className: "problem" }, icon("alert"), element("span", {}, found.problem))];
    if (!found.limits.length) return [element("p", {}, "Not reported"), element("p", { className: "muted" }, `${name} gives no numbers for this plan.`)];
    return found.limits.map((limit) => limitLine(name, limit));
  };
  return element("section", { className: "usage-card", ariaLabel: name },
    element("div", { className: "usage-head" }, element("p", { className: "item-name" }, name),
      found?.plan ? element("span", { className: "muted" }, `${upperFirst(found.plan)} plan`) : "",
      found ? element("span", { className: "muted usage-time" }, `From ${name}, ${timeLabel(found.checked)}`) : ""),
    ...body(),
    element("p", { className: "usage-bots muted" }, ...(bots.length ? [...bots.map((bot) => avatar(bot, "small")), element("span", {}, bots.map((bot) => bot.name).join(", "))] : ["No bot uses it"])));
}

function usageSection() {
  const agents = view.harnesses.filter((harness) => harness.status !== "missing" || view.bots.some((bot) => bot.harness === harness.id));
  const again = action(usage.running ? "Checking…" : "Check again", loadUsage);
  again.disabled = usage.running;
  again.dataset.key = "usage-again";
  return [
    setting("Your plans", again, "The numbers come from each agent and count your whole plan, not only your bots."),
    usage.error ? element("p", { className: "setting problem" }, icon("alert"), usage.error) : "",
    ...(agents.length ? agents.map(usageCard) : [element("p", { className: "setting muted" }, "No agent is ready. The Setup Checklist shows what to do.")]),
  ];
}

// Setup Checklist: each line comes from a real check of the core.
const checks = { list: null, running: false, error: "", fetch: "null" };
const CHECK_GROUPS = [["needs", "Needs setup", "alert"], ["unchecked", "Not checked", "clock"], ["optional", "Optional", "clock"], ["ready", "Ready", "check"]];

async function runChecks() {
  if (checks.running) return;
  Object.assign(checks, { running: true, error: "" });
  renderSetup();
  try { checks.list = await invoke("run_checks"); } catch (error) { checks.error = String(error); }
  checks.running = false;
  renderSetup();
}

// The one thing that Crewdy can do for a line, or none. The words of the core name the command or the page.
function fixFor({ id, status, fix }) {
  if (status === "ready") return id === "voice" && view.sentence ? ["Read the sentence again…", () => openSentence()] : null;
  const setupSheet = document.getElementById("setup");
  const leave = (run) => () => { setupSheet.close(); run(); };
  if (id === "first-bot") return ["Add a bot", leave(() => openAddBot())];
  const [kind, key] = id.split(/:(.*)/s);
  const bot = kind === "bot" && botOf(key);
  if (bot) {
    return status === "optional" ? ["Teach…", leave(async () => { await openPage(key); openTeach(botOf(key), bot.name); })]
      : ["Choose an agent", leave(async () => { setCollapsed("details", false); await openPage(key); chooseTab("Profile", false); document.querySelector("#profile .agents input:checked")?.focus(); })];
  }
  const [apps] = Object.keys(APPS_PANES);
  if (kind === "app" && apps) return ["Open the app", leave(() => openSettings(apps))];
  const command = fix.match(/^Run (.+?) in (?:a terminal|the Crewdy folder)/)?.[1];
  if (command) return ["Copy the command", () => copyText(command).then((copied) => copied && toast(`Copied: ${command}`))];
  if (id === "models") return [view.models_fetch?.problem ? "Try again" : "Get the speech models", () => invoke("fetch_models", {}).then(refresh).catch((error) => toast(String(error)))];
  if (id === "voice-model") return ["Get the new model…", replaceVoiceModel];
  if (id === "sentence") return ["Record one sentence…", () => openSentence()];
  if (id === "microphone" && MAC) return ["Open settings", () => invoke("open_link", { name: "microphone" }).catch((error) => toast(String(error)))];
  const site = fix.match(/ from ([a-z0-9-]+(?:\.[a-z0-9-]+)+(?:\/[a-z0-9-]+)*)/)?.[1];
  return site ? ["Open the page", () => MARKDOWN_ACTIONS.open(`https://${site}`)] : null;
}

// The recordings of the old model do not work with the new one, so the person says yes before anything changes.
async function replaceVoiceModel() {
  const yes = await confirmSheet("Get the new voice model?",
    "Crewdy downloads 30 MB. Then it forgets your voice and all wake names, because the new model cannot use the old recordings. Record each wake name again after that. Your bots, chats, and avatars stay.",
    "Get It and Forget My Voice");
  if (yes) invoke("replace_voice_model", {}).then(refresh).catch((error) => toast(String(error)));
}

const megabytes = (bytes) => Math.round(bytes / 1_000_000);

// The speech models, or only the voice model, while they come to this computer, or why they did not.
function fetchLine(check, sign) {
  const { done, total, problem } = view.models_fetch;
  if (problem) return checkLine({ ...check, detail: problem, fix: "" }, sign);
  const part = total ? Math.min(100, (done / total) * 100) : 0;
  const words = total ? `${megabytes(done)} of ${megabytes(total)} MB` : "Starting…";
  return element("li", { className: `check is-${check.status}` }, icon(sign),
    element("span", { className: "text" }, element("p", { className: "check-name" }, check.name), partBar("progressbar", check.name, part, words), element("p", { className: "muted" }, words)));
}

// The download goes on when the sheet closes. At its end the checks run again.
function renderFetch() {
  if (!document.getElementById("setup").open) return;
  const now = JSON.stringify(view.models_fetch ?? null);
  if (now === checks.fetch) return;
  const ended = now === "null";
  checks.fetch = now;
  if (ended) runChecks(); else renderSetup();
}

function checkLine(check, sign) {
  const [label, run] = fixFor(check) ?? [];
  const button = label ? element("button", { type: "button", className: "push", ariaLabel: `${label}: ${check.name}`, dataset: { key: `fix-${check.id}` } }, label) : "";
  if (run) button.addEventListener("click", run);
  return element("li", { className: `check is-${check.status}` }, icon(sign),
    element("span", { className: "text" }, element("p", { className: "check-name" }, check.name), element("p", { className: "muted" }, check.detail),
      check.fix ? element("p", { className: "check-fix" }, check.fix) : ""), button);
}

function renderSetup() {
  const list = [...(view.bots.length ? [] : [{ id: "first-bot", name: "Your first bot", status: "needs", detail: "No bots yet", fix: "" }]), ...(checks.list ?? [])];
  const left = list.filter((check) => check.status === "needs").length;
  document.getElementById("setup-count").textContent = checks.error || (checks.running ? "Checking your computer…" : left ? `${left} ${left === 1 ? "thing needs" : "things need"} setup` : "Crewdy is ready");
  const again = document.getElementById("setup-again");
  again.disabled = checks.running;
  again.textContent = checks.running ? "Checking…" : "Check again";
  const box = document.getElementById("setup-list");
  box.ariaBusy = String(checks.running);
  const shown = checks.list ? CHECK_GROUPS.map(([status, title, sign]) => [title, sign, list.filter((check) => check.status === status)]).filter(([, , items]) => items.length) : [];
  keepFocus(box, () => box.replaceChildren(...shown.map(([title, sign, items]) => element("section", { ariaLabel: title },
    element("p", { className: "check-head" }, title, element("span", { className: "muted" }, String(items.length))),
    element("ul", { className: "card checks" }, ...items.map((check) => (["models", "voice-model"].includes(check.id) && check.status !== "ready" && view.models_fetch ? fetchLine : checkLine)(check, sign)))))));
}

function openSetup() {
  if (!view) return;
  document.getElementById("setup").showModal();
  runChecks();
}

// A sentence that the person read from the checklist changes a line of it.
document.getElementById("teach").addEventListener("close", () => { if (document.getElementById("setup").open) runChecks(); });

// The voice extras: how long an answer needs no wake name, and speech over a bot.
const ANSWER_SECONDS = [0, 5, 8, 12, 20, 30];

function talkSettings() {
  const values = settingsSheet.values;
  const seconds = [...new Set([...ANSWER_SECONDS, values.follow_up_seconds])].sort((a, b) => a - b).map((value) => [String(value), value ? `${value} seconds` : "Off"]);
  const works = values.listening && values.speak_replies;
  return [
    setting("Answer with no wake name", popup("Answer with no wake name", seconds, String(values.follow_up_seconds), (value) => saveSettings({ follow_up_seconds: Number(value) })),
      "After a bot speaks, answer in this time. Say “thanks” or say nothing to end the talk. Crewdy sends only what your own voice says."),
    toggle("Speak over a bot to stop it", "cut_in", "The bot stops, and Crewdy listens to you."),
    works ? "" : element("p", { className: "setting muted" }, `These two work only while ${values.listening ? "Crewdy reads replies aloud. Turn that on in Voice." : "Crewdy listens for wake names."}`)];
}

function renderTalk() {
  const name = view.speaking ? pageOf(view.speaking)?.name ?? "A bot" : null;
  const hush = document.getElementById("hush");
  hush.hidden = !name;
  if (name) hush.ariaLabel = hush.title = `${name} speaks. Click to stop the voice.`;
  const answers = !name && view.answering ? pageOf(view.answering)?.name : null;
  const pill = document.getElementById("listen-toggle");
  pill.classList.toggle("answers", Boolean(answers));
  if (!answers) return;
  pill.querySelector(".label").textContent = `${answers} listens for your answer`;
  pill.ariaLabel = pill.title = `${answers} listens for your answer. You need no wake name. Click to turn the microphone off.`;
}

// What the person can say in place of a click. The core takes a spoken answer only when one action waits in the chat.
function spokenHint(approval) {
  const page = pageOf(approval.chat);
  const one = view.approvals.filter((item) => item.chat === approval.chat).length === 1;
  if (!view.listening || !view.models || !page?.has_word || page.name_problem || !one) return "";
  return element("p", { className: "approval-say muted" }, approval.sensitive || approval.has_file ? `Click to ${approval.fields.length ? "send" : "allow"} this one. You can also say “${page.name}, refuse”.` : `Or say “${page.name}, allow it” or “${page.name}, refuse”.`);
}
