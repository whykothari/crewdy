// The files of a chat: what the person attaches to a prompt, what a bot made, and the preview of one file. Also the model and
// the effort of a bot. The shared helpers are in app.js, which loads last. So only the functions here use app.js.

const ATTACH_COUNT = 8;
const ATTACH_SIZE = 10 * 1024 * 1024;
// A small text goes in the prompt itself, so each agent has it at once. The core takes 20,000 characters in one prompt.
const INLINE_SIZE = 8 * 1024;
const INLINE_TOTAL = 12 * 1024;
// The core gives this many files of one answer.
const MADE_SHOWN = 12;
const THUMB_PX = 176;
const THUMBS_KEPT = 300;
const THUMB_LOADS = 2;

// The files of the prompt in the text box. Each one is a small text, or a draft that the core keeps by its ID.
const attached = { files: [], last: Promise.resolve() };

function sizeText(bytes) {
  if (bytes < 1024) return `${bytes} B`;
  return bytes < 1024 * 1024 ? `${Math.round(bytes / 1024)} KB` : `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

function composerChanged() {
  renderAttachments();
  const assistant = currentChat();
  if (assistant) renderComposer(assistant, false);
  // The box takes its room from the chat, so the newest message would go under it.
  const box = document.getElementById("messages");
  if (stickToEnd) box.scrollTop = box.scrollHeight;
}

function removeAttachment(files, file) {
  const at = files.indexOf(file);
  if (at < 0) return;
  files.splice(at, 1);
  if (file.id) invoke("drop_attachment", { id: file.id }).catch(() => {});
}

function renderAttachments() {
  const list = document.getElementById("attachments");
  const { files } = attached;
  list.hidden = files.length === 0;
  keepFocus(list, () => list.replaceChildren(...files.map((file) => {
    const remove = element("button", { type: "button", className: "chip-remove", ariaLabel: `Remove ${file.name}`, title: "Remove" }, "×");
    remove.addEventListener("click", () => { removeAttachment(files, file); composerChanged(); promptBox().focus(); });
    if (file.thumb) return element("span", { className: "attached-picture", title: file.name }, element("img", { src: file.thumb, alt: file.name }), remove);
    return element("span", { className: "chip", ariaBusy: String(Boolean(file.waiting)) }, element("span", { className: "chip-name", title: file.name }, file.name), remove);
  })));
}

const readFile = (file, how) => new Promise((resolve, reject) => {
  const reader = new FileReader();
  reader.addEventListener("load", () => resolve(reader.result));
  reader.addEventListener("error", () => reject(new Error(`Crewdy cannot read ${file.name}`)));
  reader[how](file);
});

// A small copy of a picture. The large one would stay in memory for as long as the chat shows it.
async function thumbOf(url) {
  const picture = new Image();
  picture.src = url;
  await picture.decode();
  const scale = Math.min(1, Math.max(THUMB_PX / picture.naturalWidth, THUMB_PX / picture.naturalHeight));
  const canvas = element("canvas", { width: Math.max(1, Math.round(picture.naturalWidth * scale)), height: Math.max(1, Math.round(picture.naturalHeight * scale)) });
  canvas.getContext("2d").drawImage(picture, 0, 0, canvas.width, canvas.height);
  return canvas.toDataURL();
}

async function smallText(file, files) {
  const used = files.reduce((sum, other) => sum + (other.text?.length ?? 0), 0);
  if (file.size > INLINE_SIZE || used + file.size > INLINE_TOTAL) return null;
  const text = await file.text();
  // These are no text: a NUL byte is in most other files, and a small PDF can have none.
  return text.includes("\u0000") || text.startsWith("%PDF-") ? null : text;
}

async function addFile(file, item, files) {
  const text = await smallText(file, files);
  if (text !== null) return Object.assign(item, { text });
  const url = await readFile(file, "readAsDataURL");
  // An empty file has no comma in its address.
  const draft = await invoke("attach_file", { name: file.name, data: url.split(",")[1] ?? "" });
  Object.assign(item, { id: draft.id, name: draft.name });
  if (draft.kind === "picture") item.thumb = await thumbOf(url).catch(() => { throw new Error(`Crewdy cannot read the picture ${file.name}`); });
}

// The files load one after the other. The list stays the one of the chat where they were added, also when the person opens
// another chat before the end.
function attachFiles(list) {
  const { files } = attached;
  const items = [];
  for (const file of list) {
    if (files.length >= ATTACH_COUNT) { toast(`Attach up to ${ATTACH_COUNT} files to one prompt`); break; }
    if (file.size > ATTACH_SIZE) { toast(`${file.name} is larger than 10 MB`); continue; }
    const item = { name: file.name, waiting: true };
    files.push(item);
    items.push([file, item]);
  }
  composerChanged();
  promptBox().focus();
  attached.last = attached.last.then(async () => {
    for (const [file, item] of items) {
      try {
        await addFile(file, item, files);
        // The person can remove a file while it loads.
        if (!files.includes(item)) removeAttachment([item], item);
      } catch (error) {
        removeAttachment(files, item);
        toast(error.message ?? String(error));
      }
      item.waiting = false;
      composerChanged();
    }
  });
  return attached.last;
}

// The text of a prompt with its small files, and the IDs of the other ones, for `send`.
function withFiles(typed, files) {
  const small = files.filter((file) => !file.id).map((file) => `Attached file ${file.name}:\n\`\`\`\n${file.text}\n\`\`\``);
  const ids = files.flatMap((file) => file.id ?? []);
  return [[typed.trim(), ...small].filter(Boolean).join("\n\n"), ids.length ? { files: ids } : {}];
}

function pasteFiles(event) {
  const { files } = event.clipboardData;
  const text = event.clipboardData.getData("text/plain").trim();
  // A copy from a document has its text and a picture of that text. The person wants the text.
  if (!files.length || (text && ![...files].some((file) => file.name === text))) return;
  event.preventDefault();
  attachFiles([...files]);
}

const holdsFiles = (event) => event.dataTransfer?.types.includes("Files");

// A file can drop on the whole chat. Everywhere else a drop does nothing, because the window would open the file as a page.
function initDrop() {
  const chat = document.querySelector("main.chat");
  const over = (event) => currentChat() && !screen && !document.querySelector("dialog[open]") && chat.contains(event.target);
  const mark = (on) => chat.classList.toggle("dropping", Boolean(on));
  document.addEventListener("dragover", (event) => {
    if (!holdsFiles(event)) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = over(event) ? "copy" : "none";
    mark(over(event));
  });
  document.addEventListener("dragleave", (event) => { if (!event.relatedTarget) mark(false); });
  document.addEventListener("drop", (event) => {
    if (!holdsFiles(event)) return;
    event.preventDefault();
    mark(false);
    if (over(event)) attachFiles([...event.dataTransfer.files]);
  });
}

// The small pictures of the chat, by bot, path, and time of the last change. Null is a file that is gone.
const thumbs = new Map();
const thumbQueue = [];
let thumbLoads = 0;
// The most that a person can attach. A larger picture of a bot shows only in the preview.
const THUMB_BYTES = 10 * 1024 * 1024;
const thumbKey = (bot, file) => `${bot}|${file.path}|${file.time}`;

function loadThumbs() {
  while (thumbLoads < THUMB_LOADS && thumbQueue.length) {
    const { bot, file, key } = thumbQueue.shift();
    if (thumbs.has(key)) continue;
    thumbLoads += 1;
    invoke("view_file", { bot, path: file.path })
      .then((found) => (found.data ? thumbOf(found.data) : null))
      .catch(() => null)
      .then((url) => {
        thumbs.set(key, url);
        if (thumbs.size > THUMBS_KEPT) thumbs.delete(thumbs.keys().next().value);
        for (const node of document.querySelectorAll(".thumb")) if (node.dataset.thumb === key) fillThumb(node, url);
        thumbLoads -= 1;
        loadThumbs();
      });
  }
}

function fillThumb(node, url) {
  node.classList.toggle("gone", !url);
  if (url) node.replaceChildren(element("img", { src: url, alt: "" }));
}

// A chat can have many pictures, so each one loads when it comes into view.
const thumbWatch = new IntersectionObserver((entries) => {
  for (const { isIntersecting, target } of entries) {
    if (!isIntersecting) continue;
    thumbWatch.unobserve(target);
    thumbQueue.push(target.fileAsk);
  }
  loadThumbs();
}, { rootMargin: "300px" });

function thumbNode(bot, file) {
  const key = thumbKey(bot, file);
  const node = element("button", { type: "button", className: "thumb", title: file.name, ariaLabel: `Show ${file.name}`, dataset: { key: `file-${file.path}`, thumb: key } }, icon("picture"));
  node.addEventListener("click", () => openFile(bot, file));
  if (thumbs.has(key)) fillThumb(node, thumbs.get(key));
  else { node.fileAsk = { bot, file, key }; thumbWatch.observe(node); }
  return node;
}

function fileChip(bot, file) {
  const node = element("button", { type: "button", className: "file-chip", title: file.path, dataset: { key: `file-${file.path}` } },
    icon("page"), element("span", { className: "label" }, file.name), element("span", { className: "muted" }, sizeText(file.size)));
  node.addEventListener("click", () => openFile(bot, file));
  return node;
}

// The pictures first, then the other files.
function fileRow(bot, files) {
  const isPicture = (file) => file.kind === "picture" && file.size <= THUMB_BYTES;
  const line = (name, nodes) => (nodes.length ? element("div", { className: name }, ...nodes) : "");
  return element("div", { className: "file-row" },
    line("thumbs", files.filter(isPicture).map((file) => thumbNode(bot, file))),
    line("file-chips", files.filter((file) => !isPicture(file)).map((file) => fileChip(bot, file))));
}

// What a bot made or changed in a turn, below its answer.
function madeFiles(turn) {
  const all = turn.made.length < MADE_SHOWN || !botOf(turn.bot) ? "" : linkButton("All files", () => showFilesOf(turn.bot), `All files of ${nameOf(turn.bot)}`);
  return element("div", { className: "made", role: "group", ariaLabel: "Files", dataset: { key: `m${turn.id}-made` } }, element("p", { className: "muted" }, "Files"), fileRow(turn.bot, turn.made), all);
}

// The files in the details of a bot.
const loadFiles = (bot) => loadList("bot_files", bot, { bot });

async function showFilesOf(bot) {
  save("group-files", "open");
  setCollapsed("details", false);
  if (view.page !== bot) await openPage(bot);
  chooseTab("Profile", false);
  document.querySelector('#profile [data-group="files"]')?.scrollIntoView({ block: "center" });
}

function filesGroup(assistant) {
  const files = listOf("bot_files", assistant.id);
  const label = !files ? "…" : files.length < MADE_SHOWN ? countOf(files.length, "file") : `Newest ${MADE_SHOWN}`;
  return group("files", "Files", true, files?.length === 0 ? "None yet" : label,
    files?.length ? element("div", { className: "card lines" }, ...files.map((file) =>
      lineButton(`bot-file-${file.path}`, icon(file.kind === "picture" ? "picture" : "page"), file.name, dateText(file.time), () => openFile(assistant.id, file))))
      : element("p", { className: "muted note" }, `What ${assistant.name} makes in its folder shows up here`));
}

// The preview of one file. A file that a bot made can be a program, so nothing here opens it.
const viewer = { dialog: null, bot: "", file: null, asked: 0 };

function viewerDialog() {
  if (viewer.dialog) return viewer.dialog;
  const act = (label, run, tone = "") => {
    const button = element("button", { type: "button", className: `push ${tone}` }, label);
    button.addEventListener("click", run);
    return button;
  };
  const dialog = element("dialog", { id: "file-view", className: "sheet flow file-view" },
    element("h2", { id: "file-view-title" }),
    element("p", { className: "muted file-about" }),
    element("div", { className: "flow-body" }),
    element("div", { className: "flow-foot" }, element("div", { className: "flow-acts" },
      element("p", { className: "muted", role: "status" }),
      act(MAC ? "Show in Finder" : "Show in folder", () => fileCommand("show_file", () => "")),
      act("Save a copy", () => fileCommand("save_file", (path) => `Saved as ${path}`)),
      act("Done", () => dialog.close(), "default"))));
  dialog.setAttribute("aria-labelledby", "file-view-title");
  // A large picture leaves the memory with the sheet.
  dialog.addEventListener("close", () => { viewer.asked += 1; dialog.querySelector(".flow-body").replaceChildren(); });
  document.body.append(dialog);
  return (viewer.dialog = dialog);
}

const viewerStatus = (text) => {
  const line = viewer.dialog.querySelector("[role=status]");
  Object.assign(line, { textContent: text, title: text });
};

async function fileCommand(command, done) {
  try { viewerStatus(done(await invoke(command, { bot: viewer.bot, path: viewer.file.path }))); } catch (error) { viewerStatus(String(error)); }
}

function viewerBody({ file, data, text, cut }) {
  if (data) return [element("img", { src: data, alt: file.name })];
  if (text) return [element("pre", { tabIndex: 0, ariaLabel: `The text of ${file.name}` }, text), cut ? element("p", { className: "muted" }, "This is the start of the file. Save a copy to read all of it.") : ""];
  const why = { picture: "This picture is too large to show here.", text: "This file is empty.", pdf: "Crewdy shows no PDF pages. Save a copy to read it." };
  return [element("p", { className: "muted file-none" }, why[file.kind] ?? "Crewdy cannot show this kind of file.")];
}

async function openFile(bot, file) {
  const dialog = viewerDialog();
  const body = dialog.querySelector(".flow-body");
  const about = (now) => { dialog.querySelector(".file-about").textContent = [now.path, sizeText(now.size), `${dateText(now.time)}, ${clock.format(new Date(now.time * 1000))}`].join(" · "); };
  Object.assign(viewer, { bot, file });
  dialog.querySelector("h2").textContent = file.name;
  about(file);
  viewerStatus("");
  body.replaceChildren();
  const asked = (viewer.asked += 1);
  if (!dialog.open) dialog.showModal();
  dialog.querySelector(".default").focus();
  try {
    const found = await invoke("view_file", { bot, path: file.path });
    if (asked !== viewer.asked) return;
    about(found.file);
    body.replaceChildren(...viewerBody(found));
  } catch (error) {
    if (asked === viewer.asked) body.replaceChildren(element("p", { className: "muted file-none" }, String(error)));
  }
}

// The models of each agent, as the agent lists them. The core keeps the answer, and "Check again" asks the agent again.
const agentModels = new Map();
const effortName = (level) => (level === "xhigh" ? "Extra high" : level[0].toUpperCase() + level.slice(1));

function modelsOf(harness) {
  const known = agentModels.get(harness);
  if (known) return known;
  const entry = { list: null, error: "" };
  agentModels.set(harness, entry);
  invoke("list_models", { harness })
    .then((list) => { entry.list = list; })
    .catch((error) => { entry.error = String(error); })
    .finally(redraw);
  return entry;
}

function modelCard(assistant) {
  const { id, harness, harness_name: agent, model, effort } = assistant;
  const status = view.harnesses.find((item) => item.id === harness)?.status;
  const { list, error } = status === "ready" ? modelsOf(harness) : { list: null, error: "" };
  // The card keeps its place while Crewdy checks the agent.
  const none = !["ready", "unknown"].includes(status) || error || list?.length === 0;
  if (none && !model && !effort) return error ? element("p", { className: "muted note" }, `Crewdy could not read the models of ${agent}. ${error}`) : "";
  const now = list?.find((item) => (model ? item.id === model : item.is_default));
  const efforts = now?.efforts ?? [];
  const set = (model, effort) => runCommand("set_model", { bot: id, model, effort });
  const choice = (label, options, chosen, change) => {
    // While the agent answers, the choice of the person stays in view.
    const missing = chosen && !options.some(([value]) => value === chosen) ? [[chosen, list ? `${chosen} (not offered now)` : chosen]] : [];
    const select = popup(label, [["", `Default of ${agent}`], ...options, ...missing], chosen, change);
    select.disabled = !list;
    select.dataset.key = `model-${label}`;
    return element("label", { className: "row" }, element("span", {}, label), select);
  };
  const pick = (next) => {
    const item = list.find((item) => (next ? item.id === next : item.is_default));
    // A level of the old model can be unknown to the new one.
    set(next, item?.efforts.includes(effort) ? effort : "");
  };
  return element("div", { className: "card models" },
    choice("Model", (list ?? []).filter((item) => item.id).map((item) => [item.id, item.name]), model, pick),
    list && !efforts.length && !effort ? element("div", { className: "row" }, element("span", {}, "Effort"), element("span", { className: "muted" }, "Not for this model"))
      : choice("Effort", efforts.map((level) => [level, effortName(level)]), effort, (level) => set(model, level)));
}
