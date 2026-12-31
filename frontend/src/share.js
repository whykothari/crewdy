// What comes in and goes out: the import of bots, a shared chat, and a bug report. The shared helpers are in app.js, which
// loads last. So only the functions here use app.js.

// A big sheet with a title, a part that scrolls, and buttons that stay in view. Each one is made when it first opens.
function flowSheet(id, onCancel) {
  const old = document.getElementById(id);
  if (old) return old;
  const dialog = element("dialog", { id, className: "sheet flow" },
    element("h2", { id: `${id}-title`, tabIndex: -1 }), element("div", { className: "flow-body" }), element("div", { className: "flow-foot" }));
  dialog.setAttribute("aria-labelledby", `${id}-title`);
  dialog.addEventListener("cancel", (event) => { event.preventDefault(); onCancel(); });
  document.body.append(dialog);
  return dialog;
}

function drawFlow(dialog, { title, body, note = "", error = "", buttons }) {
  keepFocus(dialog, () => {
    dialog.querySelector("h2").textContent = title;
    dialog.querySelector(".flow-body").replaceChildren(...body);
    dialog.querySelector(".flow-foot").replaceChildren(
      element("p", { className: "field-error", role: "alert", hidden: !error }, error),
      element("div", { className: "flow-acts" }, element("p", { className: "muted" }, note), ...buttons));
  });
  // A button that waits has no focus, so the title takes it and the keyboard stays in the sheet.
  if (dialog.open && !dialog.contains(document.activeElement)) dialog.querySelector("h2").focus({ preventScroll: true });
}

// A new step starts at its top, with the focus on its title or its first box.
function startStep(dialog, first = "h2") {
  dialog.querySelector(".flow-body").scrollTop = 0;
  (dialog.querySelector(first) ?? dialog.querySelector("h2")).focus({ preventScroll: true });
}

function flowButton(label, run, tone = "", disabled = false) {
  const button = element("button", { type: "button", className: `push ${tone}`, disabled, dataset: { key: label } }, label);
  button.addEventListener("click", run);
  return button;
}

function tick(key, label, checked, change) {
  const input = element("input", { type: "checkbox", checked, ariaLabel: label, dataset: { key } });
  input.addEventListener("change", () => change(input.checked));
  return input;
}

// An error about a box is old as soon as the person types.
function clearError(box) {
  const line = box.closest("dialog")?.querySelector(".field-error");
  if (line) line.hidden = true;
}

// A box that writes to its place in the state and draws nothing, so an unfinished word from an input method stays.
function boundBox(tag, holder, field, props) {
  const box = element(tag, { value: holder[field], ...props });
  box.addEventListener("input", () => {
    holder[field] = box.value;
    clearError(box);
  });
  return box;
}

const fieldOf = (label, control) => element("label", { className: "field" }, element("span", {}, label), control);
const alertLine = (text) => element("p", { className: "problem is-wait" }, icon("alert"), element("span", {}, text));
const countOf = (count, one, many = `${one}s`) => `${count} ${count === 1 ? one : many}`;

// Import: pick the app and give its text, check what Crewdy found, then see the new bots.
const IMPORT_SOURCES = {
  claude: { name: "Claude", own: true, accept: ".json,.md,.txt", steps: [
    "In Claude, open Settings, then Privacy. Press Export data. Claude sends you a link by email.",
    "Download the export and unzip it. Pick the files in its projects folder, or projects.json in an older export.",
    "Or copy the instructions of one project and paste them here."] },
  codex: { name: "Codex", own: true, accept: ".md,.txt", steps: [
    "In Codex, open Settings, then Personalization. Copy the custom instructions and paste them here.",
    "Or pick an AGENTS.md file from one of your projects."] },
  gemini: { name: "Gemini", accept: ".md,.txt", steps: [
    "On gemini.google.com, open Customize, then Skills. Your Gems are there now. Some accounts still have a Gems page.",
    "Open one. Copy its name and its instructions, and paste them here.",
    "Do the same for the next one, and paste it below the first."] },
  grok: { name: "Grok Bot", accept: ".md,.txt", steps: [
    "In Grok Bot, click the name of the bot at the top of its chat. Copy its name and its instructions, and paste them here.",
    "Open each routine there. Copy its instruction and when it runs, and paste them below."] },
  other: { name: "Other app", accept: ".md,.txt,.json", steps: [
    "Copy the name and the instructions of the assistant, and paste them here.",
    "Add what it knows about you, and the work that it does on a schedule."] },
};
const IMPORT_LIMIT = 5_000_000;
const FACT_LIMIT = 300;
// The core says this when it cannot read a text by itself.
const NEEDS_AGENT = "Pick an agent first";
const importer = { step: "source", from: "claude", text: "", files: [], agent: "", ask: false, busy: false, error: "", bots: [], made: [], run: 0 };

const importSheet = () => flowSheet("import", closeImport);
const importAgent = () => view.harnesses.find((harness) => harness.id === importer.agent) ?? readyAgents()[0] ?? view.harnesses[0];
// The text goes to an agent when Crewdy has no reader for it.
const agentReads = () => !IMPORT_SOURCES[importer.from].own || importer.ask;

function openImport() {
  if (!view || importSheet().open) return;
  Object.assign(importer, { step: "source", text: "", files: [], ask: false, busy: false, error: "", bots: [], made: [] });
  drawImport();
  importSheet().showModal();
  importSheet().querySelector("input:checked").focus();
}

async function closeImport() {
  if (importer.step === "check" && !importer.busy && !await confirmSheet("Stop this import?", "Crewdy adds no bot, and your changes here are gone.", "Stop import")) return;
  // The answer of an agent that still reads is of no use now.
  importer.run += 1;
  Object.assign(importer, { step: "source", text: "", files: [], bots: [] });
  importSheet().close();
}

function drawImport() {
  drawFlow(importSheet(), { source: sourceStep, check: checkStep, done: doneStep }[importer.step]());
}

function importError(text) {
  Object.assign(importer, { error: text, busy: false });
  drawImport();
}

async function pickImportFiles(list) {
  const files = [];
  for (const file of list) {
    if (file.size > IMPORT_LIMIT) return importError(`${file.name} is too large. Use files under 5 MB.`);
    const text = await file.text();
    // A NUL byte means a binary file, such as a zip.
    if (text.includes("\u0000")) return importError(`${file.name} is not a text file. Unzip it first if it is a zip file.`);
    files.push({ name: file.name, size: file.size, text });
  }
  Object.assign(importer, { files, ask: false });
  importError("");
}

// A new Claude export has one file for each project. The core reads them as one list.
function importText() {
  const { files, from, text } = importer;
  if (!files.length) return text;
  if (from === "claude") {
    try { return JSON.stringify(files.flatMap((file) => JSON.parse(file.text))); } catch { /* Not a JSON file, so an agent reads it as text. */ }
  }
  return files.map((file) => file.text).join("\n\n");
}

function sourceChoice() {
  const choose = (from) => { Object.assign(importer, { from, ask: false, files: [], error: "" }); drawImport(); };
  return element("div", { className: "import-sources", role: "radiogroup", ariaLabel: "Where the bot comes from" }, ...Object.entries(IMPORT_SOURCES).map(([id, { name }]) => {
    const input = element("input", { type: "radio", name: "import-from", checked: id === importer.from, disabled: importer.busy, dataset: { key: `from-${id}` } });
    input.addEventListener("change", () => choose(id));
    return element("label", { className: "day" }, input, element("span", {}, name));
  }));
}

function importInput() {
  const { accept } = IMPORT_SOURCES[importer.from];
  const picker = element("input", { type: "file", accept, multiple: true, hidden: true });
  picker.addEventListener("change", () => pickImportFiles(picker.files));
  const pick = flowButton("Choose files…", () => picker.click(), "", importer.busy);
  if (importer.files.length) {
    const rows = importer.files.map((file, index) => {
      const drop = element("button", { type: "button", className: "close", ariaLabel: `Remove ${file.name}`, disabled: importer.busy }, icon("close"));
      drop.addEventListener("click", () => { importer.files.splice(index, 1); importer.ask = false; drawImport(); });
      return element("div", { className: "import-file" }, icon("page"), element("span", { className: "label" }, file.name), element("span", { className: "muted" }, `${Math.max(1, Math.round(file.size / 1024))} KB`), drop);
    });
    return [element("div", { className: "card lines", role: "group", ariaLabel: "Files" }, ...rows), pick, picker];
  }
  const box = boundBox("textarea", importer, "text", { rows: 6, disabled: importer.busy, placeholder: "Paste the text here", dataset: { key: "import-text" } });
  // Another text can be one that Crewdy reads by itself.
  box.addEventListener("input", () => { if (importer.ask) { importer.ask = false; drawImport(); } });
  return [fieldOf("Text", box), pick, picker];
}

function agentLine() {
  const agent = importAgent();
  const { from, ask } = importer;
  const how = ask ? `Crewdy cannot read this text by itself. ${agent.name} can read it, which uses a little of your plan. Crewdy takes out the keys and passwords that it knows first.`
    : from === "claude" ? `Crewdy reads project files by itself, on this computer. ${agent.name} runs the new bots.`
    : from === "codex" ? `Crewdy reads this text by itself, on this computer. ${agent.name} runs the new bot.`
    : `${agent.name} reads this text to find the bots, which uses a little of your plan. Crewdy takes out the keys and passwords that it knows first. ${agent.name} also runs the new bots.`;
  const choice = popup("Agent", view.harnesses.map((harness) => [harness.id, ["ready", "unknown"].includes(harness.status) ? harness.name : `${harness.name} (${AGENT_STATUS[harness.status][0].toLowerCase()})`]),
    agent.id, (id) => { importer.agent = id; drawImport(); });
  Object.assign(choice, { disabled: importer.busy });
  return [
    element("div", { className: "import-agent" }, element("span", {}, "Agent"), choice),
    ask ? element("div", { className: "banner", role: "alert" }, icon("alert"), element("p", {}, how)) : element("p", { className: "muted" }, how),
    agent.status !== "ready" && agent.fix ? alertLine(agent.fix) : ""];
}

function sourceStep() {
  const { from, busy, error } = importer;
  const reads = agentReads();
  return {
    title: "Import a bot",
    body: [
      element("p", { className: "muted" }, "Bring a bot from another app. Crewdy copies its text once, and the bot in the other app stays as it is."),
      sourceChoice(),
      element("ol", { className: "import-steps" }, ...IMPORT_SOURCES[from].steps.map((step) => element("li", {}, step))),
      ...importInput(),
      ...agentLine(),
      element("p", { className: "muted" }, "Use only text that you trust. Text from someone else can hold instructions that your new bot follows.")],
    note: busy ? (reads ? `${importAgent().name} reads the text. This can take a minute.` : "Crewdy reads the text…") : "",
    error,
    buttons: [flowButton("Cancel", closeImport), flowButton(reads ? `Read with ${importAgent().name}` : "Find the bots", readImport, "default", busy)],
  };
}

async function readImport() {
  const text = importText();
  if (!text.trim()) return importError("Pick a file or paste a text first");
  const reads = agentReads();
  const run = (importer.run += 1);
  Object.assign(importer, { busy: true, error: "" });
  drawImport();
  let found;
  try {
    // With no agent the core refuses a text that it cannot read itself. So the person knows it before an agent gets the text.
    found = await invoke("preview_import", { from: importer.from, text, harness: reads ? importAgent().id : "" });
  } catch (error) {
    if (run !== importer.run) return;
    if (!reads && String(error) === NEEDS_AGENT) {
      importer.ask = true;
      return importError("");
    }
    return importError(String(error));
  }
  if (run !== importer.run) return;
  const picked = (value) => ({ on: true, value });
  importer.bots = found.map((bot, index) => ({ ...bot, on: true, open: index === 0, key: `bot-${index}`, memories: bot.memories.map(picked), routines: bot.routines.map((routine) => ({ ...routine, on: true })) }));
  Object.assign(importer, { step: "check", busy: false });
  drawImport();
  startStep(importSheet());
}

const IMPORT_TIMES = [["day", "Every day"], ["weekdays", "Weekdays"], ...[1, 2, 3, 4, 5, 6, 0].map((day) => [`day-${day}`, null, day]), ["hour", "Every hour"]];

// The common schedules. Any other line that came in stays as it is until the person picks one.
function importSchedule(routine, key) {
  const plan = planOf(routine.schedule);
  const chosen = plan.kind === "days" && plan.days.length === 1 ? `day-${plan.days[0]}` : plan.kind === "day" || plan.kind === "weekdays" || plan.kind === "hour" ? plan.kind : "other";
  const change = (next) => { Object.assign(routine, { schedule: lineOf({ ...plan, ...next }), guessed: false }); drawImport(); };
  const kinds = IMPORT_TIMES.map(([kind, label, day]) => [kind, label ?? `Every ${dayName(day, "long")}`]);
  const kind = popup("How often", chosen === "other" ? [["other", scheduleText(routine.schedule)], ...kinds] : kinds, chosen, (value) =>
    change(value.startsWith("day-") ? { kind: "days", days: [Number(value.slice(4))] } : { kind: value }));
  kind.dataset.key = `${key}-kind`;
  const time = element("input", { type: "time", value: plan.time, ariaLabel: "Time", required: true, dataset: { key: `${key}-time` } });
  time.addEventListener("change", () => { if (time.value) change({ time: time.value }); });
  return element("div", { className: "when" }, kind, chosen === "other" || chosen === "hour" ? "" : time);
}

function factRow(bot, fact, index) {
  const rows = Math.min(5, Math.ceil(fact.value.length / 72) || 1);
  const box = boundBox(rows > 1 || fact.value.includes("\n") ? "textarea" : "input", fact, "value", { ...(rows > 1 ? { rows } : { type: "text" }), ariaLabel: `Fact ${index + 1}`, disabled: !fact.on });
  return element("div", { className: "import-line", dataset: { key: `${bot.key}-fact-${index}` } },
    tick("on", `Import fact ${index + 1}`, fact.on, (on) => { fact.on = on; drawImport(); }), box);
}

function routineRow(bot, routine, index) {
  const key = `${bot.key}-routine-${index}`;
  return element("div", { className: "import-line", dataset: { key } },
    tick("on", `Import routine ${index + 1}`, routine.on, (on) => { routine.on = on; drawImport(); }),
    element("fieldset", { className: "import-routine", disabled: !routine.on },
      boundBox("input", routine, "name", { type: "text", maxLength: 60, ariaLabel: "Name of the routine", placeholder: "Name" }),
      boundBox("textarea", routine, "instruction", { rows: 2, maxLength: 5000, ariaLabel: "What the bot must do" }),
      importSchedule(routine, key),
      routine.guessed && routine.on ? alertLine("Crewdy could not read the time, so check it here.") : ""));
}

function importCard(bot) {
  const change = (next) => { Object.assign(bot, next); drawImport(); };
  const facts = bot.memories.filter((fact) => fact.on).length;
  const jobs = bot.routines.filter((routine) => routine.on).length;
  const holds = [facts && countOf(facts, "fact"), jobs && countOf(jobs, "routine")].filter(Boolean).join(" · ");
  const open = bot.on && bot.open;
  const toggle = element("button", { type: "button", className: "import-toggle", ariaExpanded: String(open), disabled: !bot.on, dataset: { key: "open" } },
    element("span", { className: "item-name" }, bot.name || "No name"), element("span", { className: "muted" }, bot.on ? holds : "Stays out"));
  toggle.addEventListener("click", () => change({ open: !bot.open }));
  const name = boundBox("input", bot, "name", { type: "text", maxLength: 20, autocomplete: "off", spellcheck: false, dataset: { key: "name" } });
  name.addEventListener("input", () => { toggle.querySelector(".item-name").textContent = name.value || "No name"; });
  return element("section", { className: `card import-bot${bot.on ? "" : " is-out"}`, ariaLabel: bot.name, dataset: { key: bot.key } },
    element("div", { className: "import-head" }, tick("on", `Import ${bot.name}`, bot.on, (on) => change({ on })), toggle),
    open ? element("div", { className: "import-fields" },
      ...(bot.notes ?? []).map(alertLine),
      element("div", { className: "import-pair" }, fieldOf("Name, which is also the wake word", name), fieldOf("Role", boundBox("input", bot, "role", { type: "text", maxLength: 120, autocomplete: "off" }))),
      fieldOf("Instructions", boundBox("textarea", bot, "instructions", { rows: 6, maxLength: 20_000 })),
      ...(bot.memories.length ? [element("h3", {}, "What it knows about you"), ...bot.memories.map((fact, index) => factRow(bot, fact, index))] : []),
      ...(bot.routines.length ? [element("h3", {}, "Routines"), element("p", { className: "muted" }, "They come in turned off. Turn on each one when you are ready."), ...bot.routines.map((routine, index) => routineRow(bot, routine, index))] : []),
      bot.apps.length ? element("p", { className: "muted import-apps" }, `It used ${bot.apps.join(", ")}. Sign-ins do not move, so connect each app again in Crewdy.`) : "") : "");
}

function checkStep() {
  const { bots, busy, error } = importer;
  const count = bots.filter((bot) => bot.on).length;
  return {
    title: bots.length === 1 ? "Check this bot" : `Check these ${bots.length} bots`,
    body: [element("p", { className: "muted" }, "Nothing is in your crew yet. Read the instructions, change what you want, and untick what must stay out."), ...bots.map(importCard)],
    note: busy ? "Adding…" : `${importAgent().name} runs ${count === 1 ? "this bot" : "these bots"}.`,
    error,
    buttons: [
      flowButton("Back", () => { Object.assign(importer, { step: "source", error: "" }); drawImport(); startStep(importSheet()); }, "", busy),
      flowButton("Cancel", closeImport, "", busy),
      flowButton(count === 1 ? "Add 1 bot" : `Add ${count} bots`, addImported, "default", busy || !count)],
  };
}

// The first thing that the core would refuse, with the bot and the box that it is in.
function importProblem(bots) {
  const names = bots.map((bot) => bot.name.trim().toLowerCase());
  for (const [index, bot] of bots.entries()) {
    const name = bot.name.trim();
    const used = view.bots.some((other) => other.name.toLowerCase() === names[index]) || names.indexOf(names[index]) < index;
    if (!WAKE_NAME.test(name)) return [bot, "[data-key=name]", "Use 2 to 20 English letters and spaces for the name"];
    if (used) return [bot, "[data-key=name]", `Another bot has the name ${name}. Use a different one.`];
    const long = bot.memories.findIndex((fact) => fact.on && fact.value.trim().length > FACT_LIMIT);
    if (long >= 0) return [bot, `[data-key="${bot.key}-fact-${long}"] textarea`, `Fact ${long + 1} of ${name} is too long. Use ${FACT_LIMIT} characters or fewer.`];
    const empty = bot.routines.findIndex((routine) => routine.on && !routine.instruction.trim());
    if (empty >= 0) return [bot, `[data-key="${bot.key}-routine-${empty}"] textarea`, `Type what routine ${empty + 1} of ${name} must do, or untick it.`];
  }
  return null;
}

async function addImported() {
  const chosen = importer.bots.filter((bot) => bot.on);
  const [bot, box, problem] = importProblem(chosen) ?? [];
  if (problem) {
    bot.open = true;
    importError(problem);
    return importSheet().querySelector(`[data-key="${bot.key}"] ${box}`).focus();
  }
  const bots = chosen.map(({ name, role, instructions, memories, routines, apps }) => ({
    name: name.trim(), role: role.trim(), instructions, apps,
    memories: memories.filter((fact) => fact.on && fact.value.trim()).map((fact) => fact.value.trim()),
    routines: routines.filter((routine) => routine.on).map((routine) => ({ name: routine.name.trim(), instruction: routine.instruction.trim(), schedule: routine.schedule })) }));
  Object.assign(importer, { busy: true, error: "" });
  drawImport();
  let ids;
  try {
    ids = await invoke("apply_import", { from: importer.from, bots, harness: importAgent().id });
  } catch (error) {
    return importError(String(error));
  }
  await refresh();
  Object.assign(importer, { step: "done", busy: false, text: "", files: [], made: ids.map((id, index) => ({ id, routines: bots[index].routines.length, apps: bots[index].apps })) });
  drawImport();
  startStep(importSheet());
}

function doneStep() {
  const { made } = importer;
  const rows = made.flatMap(({ id }) => {
    const bot = botOf(id);
    if (!bot) return [];
    const teach = flowButton("Teach name…", () => openTeach(bot, bot.name));
    teach.ariaLabel = `Teach the name ${bot.name}`;
    const open = flowButton("Open chat", async () => { await closeImport(); await openPage(id); });
    open.ariaLabel = `Open the chat with ${bot.name}`;
    return [element("div", { className: "import-made", dataset: { key: id } }, avatar(bot), element("span", { className: "label" }, element("span", { className: "item-name" }, bot.name), element("span", { className: "muted" }, bot.role)), teach, open)];
  });
  const apps = [...new Set(made.flatMap((bot) => bot.apps))];
  return {
    title: made.length === 1 ? "Your bot is in the crew" : `${made.length} bots are in the crew`,
    body: [
      element("div", { className: "card" }, ...rows),
      element("ul", { className: "import-next" },
        element("li", {}, "Teach the name of each bot, so you can call it by voice."),
        made.some((bot) => bot.routines) ? element("li", {}, "The routines are off. Turn them on in the Routines tab of each bot.") : "",
        apps.length ? element("li", {}, `Connect these apps again: ${apps.join(", ")}.`) : "")],
    buttons: [flowButton("Done", closeImport, "default")],
  };
}

// Share: the person picks the messages and sees the exact file. Crewdy saves it on this computer and sends nothing.
const MASK = "••••••";
const DETAIL_KINDS = { email: "Email", phone: "Phone number", folder: "Folder with your user name", name: "Name" };
const sharing = { chat: null, name: "", turns: [], details: [], picked: new Set(), kept: new Set(), shown: [], asked: 0, tools: false, busy: false, error: "", path: "" };

const shareSheet = () => flowSheet("share-chat", () => shareSheet().close());

async function openShare(chat) {
  let found;
  try { found = await invoke("share_preview", { chat: chat.id }); } catch (error) { return toast(String(error)); }
  if (shareSheet().open) return;
  Object.assign(sharing, { chat, ...found, picked: new Set(found.turns.map((turn) => turn.id)), kept: new Set(), shown: [], asked: sharing.asked + 1, tools: false, busy: false, error: "", path: "" });
  drawShare();
  shareSheet().showModal();
  startStep(shareSheet());
}

const takenOut = () => sharing.details.filter((detail) => !sharing.kept.has(detail.text)).map((detail) => detail.text);
// The core writes the file, so each text here comes from it.
async function keepDetail(text, keep) {
  if (keep) sharing.kept.add(text); else sharing.kept.delete(text);
  const [asked, kept] = [sharing.asked + 1, [...sharing.kept]];
  Object.assign(sharing, { asked, busy: true, error: "" });
  drawShare();
  let found;
  try {
    const { name, turns } = await invoke("share_preview", { chat: sharing.chat.id, hide: takenOut() });
    found = { name, turns, shown: kept };
  } catch (error) {
    // The choices go back to the ones that the preview shows.
    found = { kept: new Set(sharing.shown), error: String(error) };
  }
  // After a newer choice, or for another chat, this answer is old.
  if (asked !== sharing.asked) return;
  Object.assign(sharing, found);
  sharing.busy = false;
  drawShare();
}

// What goes in the file.
const partsOf = (turn) => [turn.prompt, ...(sharing.tools ? turn.calls : []), turn.answer].filter(Boolean);
const pickedTurns = () => sharing.turns.filter((turn) => sharing.picked.has(turn.id));

function shareTurn(turn, index) {
  const { turns, picked, tools } = sharing;
  const on = picked.has(turn.id);
  const line = firstLine(turn.prompt || turn.answer);
  const pick = tick(`turn-${turn.id}`, `Message ${index + 1} of ${turns.length}: ${line.slice(0, 80)}`, on, (yes) => { if (yes) picked.add(turn.id); else picked.delete(turn.id); drawShare(); });
  const from = linkButton("Start here", () => { sharing.picked = new Set(turns.slice(index).map((item) => item.id)); drawShare(); }, `Start at message ${index + 1}`);
  from.dataset.key = `start-${turn.id}`;
  const part = (className, author, ...nodes) => element("div", { className }, element("p", { className: "share-author" }, author), ...nodes);
  const bot = [...(tools ? turn.calls.map((call) => element("pre", {}, call)) : []), turn.answer ? element("p", { className: "share-words" }, turn.answer) : ""].filter(Boolean);
  return element("article", { className: `share-turn${on ? "" : " is-out"}` }, pick,
    on ? element("div", { className: "share-parts" },
      turn.prompt ? part("share-me", turn.author, element("p", { className: "share-words" }, turn.prompt)) : "",
      bot.length ? part("share-bot", turn.bot, ...bot) : "")
      : element("p", { className: "share-short muted" }, line),
    index ? from : "");
}

function detailsCard() {
  const texts = pickedTurns().flatMap(partsOf);
  const shown = sharing.details.filter((detail) => [...detail.turns, ...(sharing.tools ? detail.tools : [])].some((id) => sharing.picked.has(id)));
  const keys = texts.reduce((sum, text) => sum + text.split(MASK).length - 1, 0);
  const rows = shown.map((detail) => {
    const out = !sharing.kept.has(detail.text);
    return element("label", { className: "pick" },
      tick(`detail-${detail.text}`, `Take out ${detail.text}`, out, (yes) => keepDetail(detail.text, !yes)),
      element("span", { className: "label" }, element("span", { className: out ? "share-gone" : "" }, detail.text), element("span", { className: "muted" }, `${DETAIL_KINDS[detail.kind] ?? "Private detail"} · ${out ? "taken out" : "stays in the file"}`)));
  });
  return [
    rows.length ? element("div", { className: "picks share-details", role: "group", ariaLabel: "Private details to take out" }, ...rows) : "",
    element("p", { className: "muted" }, [keys ? `${countOf(keys, "key or password", "keys or passwords")} taken out already.` : "", rows.length ? "" : "No email, phone number, or folder name found.",
      "Crewdy cannot find everything, so read the file too."].filter(Boolean).join(" "))];
}

function shareStep() {
  const { chat, name, turns, picked, tools, busy, error } = sharing;
  const count = picked.size;
  const all = tick("share-all", "All messages", count === turns.length, (yes) => { sharing.picked = new Set(yes ? turns.map((turn) => turn.id) : []); drawShare(); });
  all.indeterminate = count > 0 && count < turns.length;
  const calls = pickedTurns().reduce((sum, turn) => sum + turn.calls.length, 0);
  const toolSwitch = element("input", { type: "checkbox", role: "switch", className: "switch", checked: tools, dataset: { key: "share-tools" } });
  toolSwitch.addEventListener("change", () => { sharing.tools = toolSwitch.checked; drawShare(); });
  return {
    title: `Share the chat with ${chat.name}`,
    body: [
      element("div", { className: "share-options" },
        element("p", { className: "muted" }, "Crewdy saves the chat as one web page in your Downloads folder. It uploads nothing, so you send the file yourself."),
        element("h3", {}, "Messages"),
        element("label", { className: "pick share-all" }, all, element("span", {}, count === turns.length ? `All ${countOf(count, "message")}` : `${count} of ${countOf(turns.length, "message")}`)),
        element("p", { className: "muted" }, "Untick a message to leave it out."),
        element("h3", {}, "Tool details"),
        element("label", { className: "share-switch" }, element("span", {}, element("span", {}, "Put them in the file"), element("span", { className: "muted" }, calls ? `The commands and results of ${countOf(calls, "step")}` : "These messages have none")), toolSwitch),
        element("h3", {}, "Private details"),
        ...detailsCard()),
      element("section", { className: "share-file", ariaLabel: "The file", tabIndex: 0 },
        element("p", { className: "share-name" }, name), element("p", { className: "muted" }, "A read-only copy of a Crewdy chat"), ...turns.map(shareTurn))],
    note: "Anyone who gets the file can read it, and you cannot take it back.",
    error,
    buttons: [flowButton("Cancel", () => shareSheet().close()), flowButton("Save file", saveShare, "default", busy || !count)],
  };
}

function savedStep() {
  const { path } = sharing;
  const copy = flowButton("Copy path", () => copyText(path).then((copied) => copied && toast("Path copied")));
  return {
    title: "The file is ready",
    body: [element("div", { className: "share-saved" },
      element("p", {}, "It is on this computer only. Send it as you send any other file. It opens in any browser."),
      element("p", { className: "card share-path" }, path))],
    buttons: [copy, flowButton("Done", () => shareSheet().close(), "default")],
  };
}

function drawShare() {
  const file = shareSheet().querySelector(".share-file");
  const top = file?.scrollTop ?? 0;
  drawFlow(shareSheet(), sharing.path ? savedStep() : shareStep());
  shareSheet().classList.toggle("wide", !sharing.path);
  const next = shareSheet().querySelector(".share-file");
  if (next) next.scrollTop = top;
}

async function saveShare() {
  const { chat, tools } = sharing;
  Object.assign(sharing, { busy: true, error: "" });
  drawShare();
  try {
    sharing.path = await invoke("share_chat", { chat: chat.id, turns: pickedTurns().map((turn) => turn.id), tools, hide: takenOut() });
  } catch (error) {
    sharing.error = String(error);
  }
  sharing.busy = false;
  drawShare();
  if (sharing.path) startStep(shareSheet());
}

// Bug report: the person writes, reads the exact report, and submits it on GitHub. What they wrote stays until then.
const reporting = { step: "write", steps: "", title: "", body: "", busy: false, error: "" };

const reportSheet = () => flowSheet("report", () => reportSheet().close());

function openReport() {
  if (!view || reportSheet().open) return;
  Object.assign(reporting, { step: "write", busy: false, error: "" });
  drawReport();
  reportSheet().showModal();
  startStep(reportSheet(), "textarea");
}

function drawReport() {
  drawFlow(reportSheet(), reporting.step === "write" ? writeStep() : reviewStep());
}

function writeStep() {
  const { busy, error } = reporting;
  const crashed = view.crashed;
  return {
    title: "Report a problem",
    body: [
      crashed ? element("div", { className: "banner" }, icon("alert"), element("p", {}, "Crewdy stopped with an error the last time. The report has that error, and you see all of it first.")) : "",
      fieldOf(crashed ? "What did you do before that? (optional)" : "What went wrong, and what did you do before that?",
        boundBox("textarea", reporting, "steps", { rows: 7, maxLength: 2500, placeholder: "For example, I pressed Stop, and the bot went on with its answer", dataset: { key: "report-steps" } })),
      element("p", { className: "muted" }, "Crewdy adds its version, your system, and your agents. It adds no chat, no memory, and no file.")],
    error,
    buttons: [flowButton("Cancel", () => reportSheet().close()), flowButton("See the report", buildReport, "default", busy)],
  };
}

async function buildReport() {
  try {
    const { title, body } = await invoke("build_report", { error: "", steps: reporting.steps });
    Object.assign(reporting, { step: "review", title, body, error: "" });
  } catch (error) {
    reporting.error = String(error);
    drawReport();
    return reportSheet().querySelector("textarea").focus();
  }
  drawReport();
  startStep(reportSheet());
}

function reviewStep() {
  const { body, busy, error } = reporting;
  return {
    title: "Check the report",
    body: [
      element("div", { className: "banner" }, icon("alert"),
        element("p", {}, "This is public. GitHub gets this text when its page opens, and anyone can read it after you submit it there.")),
      element("p", { className: "muted" }, "This is all of the report. Change or delete any line. Crewdy took out the keys, emails, phone numbers, and user names that it found."),
      fieldOf("Title", boundBox("input", reporting, "title", { type: "text", maxLength: 120, autocomplete: "off", dataset: { key: "report-title" } })),
      fieldOf("Report", boundBox("textarea", reporting, "body", { className: "report-body", rows: Math.min(18, body.split("\n").length + 1), spellcheck: false, dataset: { key: "report-body" } }))],
    note: "You need a GitHub account.",
    error,
    buttons: [
      flowButton("Back", () => { Object.assign(reporting, { step: "write", error: "" }); drawReport(); startStep(reportSheet(), "textarea"); }, "", busy),
      flowButton("Cancel", () => reportSheet().close(), "", busy), flowButton("Open GitHub", sendReport, "default", busy)],
  };
}

async function sendReport() {
  const { title, body } = reporting;
  Object.assign(reporting, { busy: true, error: "" });
  drawReport();
  try {
    await invoke("send_report", { report: { title, body } });
  } catch (error) {
    Object.assign(reporting, { busy: false, error: String(error) });
    return drawReport();
  }
  Object.assign(reporting, { busy: false, steps: "", title: "", body: "" });
  reportSheet().close();
  toast("The report is open in your browser. Submit it there.", TOAST_PATH_MS);
  await refresh();
}

// After a crash, one quiet line above the chat until the person answers it.
function renderCrash() {
  const old = document.getElementById("crash");
  if (old || !view.crashed) {
    if (old) old.hidden = !view.crashed;
    return;
  }
  const no = flowButton("Not now", () => runCommand("forget_crash", {}));
  const bar = element("div", { id: "crash", className: "retry-bar crash", role: "group", ariaLabel: "Crewdy stopped with an error" },
    element("div", { className: "text" }, element("p", {}, "Crewdy stopped with an error the last time"), element("p", { className: "muted" }, "Nothing was sent. You can send a report.")),
    no, flowButton("Report…", openReport));
  document.getElementById("needs-bar").after(bar);
}
