// Tasks and Pages: the two screens that show the work of all bots, in the place of the chat. The shared helpers and the
// lists from the core are in app.js. This file loads first, because app.js draws a screen as soon as it runs. So only the
// functions here use app.js.

const screenBox = document.getElementById("screen");

// A name that opens nothing, or a button of the screen. key keeps the focus when the screen draws again.
function screenButton(label, run, tone = "", key = label) {
  const button = element("button", { type: "button", className: `push ${tone}`, dataset: { key } }, label);
  button.addEventListener("click", run);
  return button;
}

const screenHead = (title, ...tools) => element("header", { className: "screen-head" }, element("h1", { tabIndex: -1 }, title), ...tools);
const toScreenHead = () => screenBox.querySelector("h1")?.focus({ preventScroll: true });

// The filter of both screens: all, one bot, or one chat. The main chat of a bot has the ID of the bot.
function fromPopup(value, change, extra = []) {
  const items = [...view.bots, ...view.chats].map((item) => [item.id, item.name]);
  return popup("Show from", [["", "All bots"], ...items, ...extra], value, change);
}

const isFrom = (id, { bot, chat = bot }) => !id || bot === id || mainOf(chat) === id;
// A page belongs to a bot and not to a chat. So a chat shows the pages of its bots.
const isPageFrom = (id, page) => !id || (id === DELETED ? !page.bot : page.bot === id || Boolean(chatOf(id)?.bots.includes(page.bot)));
const DELETED = "deleted";

const names = () => [...view.bots, ...view.chats].map((item) => [item.id, item.name, item.avatar, item.mascot?.color, item.bots]);

// Tasks: what waits for the person, what the bots work on, and what is ready.
const taskList = { filter: "" };

function openTaskList(filter = "") {
  taskList.filter = filter;
  if (screen === "tasks") return redraw();
  return openPage("tasks");
}

const placeText = ({ bot, chat }) => {
  const main = mainOf(chat);
  return `${nameOf(bot)}${bot === main ? "" : ` in ${chatOf(main)?.name ?? "a deleted chat"}`}${main === chat ? "" : ", on the side"}`;
};

function whoLine(item, time) {
  return element("div", { className: "task-who" }, avatar(botOf(item.bot) ?? {}, "small"), element("span", { className: "label muted" }, placeText(item)), element("span", { className: "muted" }, age(time)));
}

// The list draws again without the card that had the focus, so the focus goes to the card that took its place.
function focusNear(index) {
  if (screenBox.contains(document.activeElement)) return;
  const cards = [...screenBox.querySelectorAll(".task")].filter((card) => card.getClientRects().length);
  const next = cards[Math.min(index, cards.length - 1)]?.querySelector("button");
  if (next) next.focus({ preventScroll: true }); else toScreenHead();
}

const indexOfTask = (key) => [...screenBox.querySelectorAll(".task")].findIndex((card) => card.dataset.key === key);

async function answerTask(task) {
  await openPage(task.chat);
  const bot = botOf(task.bot);
  if (bot && currentChat()?.id === task.chat) writeTo(currentChat(), bot);
}

function taskCard(task) {
  const key = `task-${task.id}`;
  const change = (command, args) => async () => {
    const index = indexOfTask(key);
    if (await runCommand(command, args)) focusNear(index);
  };
  const resolved = task.state === "resolved";
  const again = async () => {
    const index = indexOfTask(key);
    await retryTurn(task.title, task.chat, task.turn);
    focusNear(index);
  };
  const strong = (button) => { button.classList.add("default"); return button; };
  return element("div", { className: "card item task", role: "group", ariaLabel: task.title, dataset: { key } },
    whoLine(task, task.updated),
    element("p", { className: "item-text item-name" }, task.title),
    task.message ? element("p", { className: task.state === "failed" ? "problem" : "item-text" }, task.state === "failed" ? icon("alert") : "", element("span", {}, task.message)) : "",
    element("div", { className: "item-acts" },
      task.can_retry ? strong(linkButton("Try again", again, `Try again: ${task.title}`)) : "",
      !pageOf(task.chat) ? "" : task.state === "needs_input" ? strong(linkButton("Answer in chat", () => answerTask(task), `Answer in chat: ${task.title}`))
        : linkButton("Open chat", () => openPage(task.chat), `Open chat: ${task.title}`),
      resolved ? linkButton("Reopen", change("resolve_task", { id: task.id, resolved: false }), `Reopen: ${task.title}`)
        : linkButton("Mark done", change("resolve_task", { id: task.id, resolved: true }), `Mark done: ${task.title}`)));
}

// An approval has the same card here and in its chat, and one answer ends both.
function approvalTask(approval) {
  const key = `approval-${approval.id}`;
  let index = 0;
  const card = approvalCard(botOf(approval.bot) ?? { name: "Deleted bot" }, approval, () => focusNear(index));
  card.addEventListener("click", () => { index = indexOfTask(key); }, { capture: true });
  card.classList.add("task");
  card.dataset.key = key;
  card.prepend(whoLine(approval, approval.created));
  card.querySelector(".buttons").prepend(linkButton("Open chat", () => openChat(approval.chat), `Open chat: ${approval.title}`));
  return card;
}

function taskParts(tasks, ideas) {
  const { filter } = taskList;
  const shown = tasks.filter((task) => isFrom(filter, task));
  const inState = (...states) => states.flatMap((state) => shown.filter((task) => task.state === state)).map(taskCard);
  const approvals = view.approvals.filter((approval) => isFrom(filter, approval)).sort((a, b) => a.created - b.created).map(approvalTask);
  const part = (title, cards) => (cards.length ? [element("h2", {}, title), element("div", { className: "task-list" }, ...cards)] : []);
  const done = inState("resolved");
  const parts = [
    ...part("Needs you", [...approvals, ...inState("needs_input", "failed")]),
    ...part("Working", inState("working")),
    ...part("Ready for review", inState("review")),
    ...part("Ideas", ideas.filter((idea) => isFrom(filter, idea)).map(ideaCard))];
  return [
    ...(parts.length ? parts : [noTasks(filter)]),
    ...(done.length ? [group("tasks-done", "Done", true, String(done.length), element("div", { className: "task-list" }, ...done))] : [])];
}

// With no task, the next step is a prompt to a bot.
function noTasks(filter) {
  const ask = element("button", { type: "button", className: "push", dataset: { key: "ask-a-bot" } }, filter ? `Ask ${nameOf(filter)}` : "Ask a bot");
  ask.addEventListener("click", async () => { await openPage(filter || view.bots.find((bot) => bot.primary)?.id || view.bots[0].id); promptBox().focus(); });
  return element("div", { className: "tab-empty empty-screen" }, element("p", { className: "empty-name" }, filter ? "Nothing is open here" : "Nothing is open"),
    element("p", {}, "A bot adds a task here when its work takes more than a few steps."), view.bots.length ? ask : "");
}

function renderTasks(box) {
  if (!pageOf(taskList.filter)) taskList.filter = "";
  const list = lists.get(listName("list_tasks", ""));
  const signature = JSON.stringify(["tasks", taskList.filter, list?.json, lists.get(listName("list_ideas", ""))?.json, view.approvals, view.approvals.map(approvalKey), names()]);
  drawChanged(box, signature, () => [element("div", { className: "screen-in" },
    screenHead("Tasks", fromPopup(taskList.filter, (id) => { taskList.filter = id; redraw(); })),
    ...(list?.list ? taskParts(list.list, listOf("list_ideas", "") ?? []) : [element("p", { className: "tab-empty" }, "Loading…")]))]);
}

// Pages: the texts that the bots and the person keep.
// `edit` is the text that the person changes now. It stays while another part of the window is open.
const library = { id: 0, filter: "", query: "", edit: null, versions: false, version: 0 };
const PAGE_KINDS = { doc: "Document", plan: "Plan", brief: "Brief", dashboard: "Dashboard" };

const isEdited = () => Boolean(library.edit) && (library.edit.title !== library.edit.start.title || library.edit.body !== library.edit.start.body);

async function dropEdit() {
  if (isEdited() && !await confirmSheet("Discard your changes?", `Your changes to “${library.edit.start.title}” are not saved.`, "Discard")) return false;
  library.edit = null;
  return true;
}

// Opens one page, or the list when id is 0.
async function openLibrary(id = 0, filter = "") {
  const resume = !id && !filter && screen !== "pages" && isEdited();
  if (!resume) {
    if (library.edit?.id !== id && !await dropEdit()) return;
    Object.assign(library, { id, versions: false, version: 0 });
    if (!id) Object.assign(library, { filter, query: "" });
  }
  if (screen !== "pages") return openPage("pages");
  redraw();
  screenBox.scrollTop = 0;
  toScreenHead();
  await SCREENS.pages.load();
}

async function loadPagesScreen() {
  const { id, versions } = library;
  await Promise.all([loadPages(), id && loadPage(id), id && loadComments(id), id && versions && loadList("page_versions", id, { id })]);
}

// A page that is not there any more closes its reader. A text in the editor stays, so the person can copy it.
async function loadPage(id) {
  if (await loadList("read_page", id, { id }) || library.id !== id || library.edit) return;
  library.id = 0;
  redraw();
}

// The start of a page with no Markdown signs. The items of a list and the head of a code block need words of their own.
const partText = (node) => (node.matches("ul, ol") ? [...node.children].map((item) => item.textContent).join(", ") : (node.querySelector("pre") ?? node).textContent);
// The start of a page with no headings, because the title of the page is above it.
const plainText = (body) => markdown(body, MARKDOWN_ACTIONS).filter((node) => !node.matches("h3, h4")).map(partText).join(" · ") || "Nothing on this page yet";

function pageCard(page) {
  const card = element("button", { type: "button", className: "card page-card", dataset: { key: `page-${page.id}` } },
    element("span", { className: "item-name" }, page.title),
    element("span", { className: "page-start" }, plainText(page.body)),
    element("span", { className: "muted" }, [PAGE_KINDS[page.kind], page.bot ? nameOf(page.bot) : "Deleted bot", dateText(page.updated)].join(" · ")));
  card.addEventListener("click", () => openLibrary(page.id));
  return card;
}

function drawPageList(box, pages) {
  const query = library.query.trim().toLowerCase();
  const shown = pages.filter((page) => isPageFrom(library.filter, page) && page.title.toLowerCase().includes(query));
  const none = pages.length ? "No page matches" : "No pages yet. Ask a bot to make one, such as “make a page with my trip plan”.";
  box.replaceChildren(...(shown.length ? shown.map(pageCard) : [element("p", { className: "tab-empty" }, none)]));
}

function libraryParts(pages) {
  const list = element("div", { className: "page-list" });
  const search = element("input", { type: "search", placeholder: "Search by title", ariaLabel: "Search pages by title", value: library.query, dataset: { key: "page-search" } });
  // Only the list draws again, so the box keeps an unfinished word from an input method.
  search.addEventListener("input", () => { library.query = search.value; drawPageList(list, pages); });
  const extra = pages.some((page) => !page.bot) ? [[DELETED, "Deleted bots"]] : [];
  drawPageList(list, pages);
  return [screenHead("Pages", search, fromPopup(library.filter, (id) => { library.filter = id; redraw(); }, extra)), list];
}

const pageMeta = (page) => [PAGE_KINDS[page.kind], page.bot ? nameOf(page.bot) : "Deleted bot", timeLabel(page.updated), `Version ${page.revision}`].join(" · ");
const pageBody = ({ body }) => element("article", { className: "reply page-body" }, ...(body.trim() ? markdown(body, MARKDOWN_ACTIONS) : [element("p", { className: "muted" }, "This page is empty")]));

function backToList() {
  const button = element("button", { type: "button", className: "back-link", dataset: { key: "all-pages" } }, icon("back"), "All pages");
  button.addEventListener("click", () => openLibrary());
  return button;
}

const focusKeyOnScreen = (key) => screenBox.querySelector(`[data-key="${key}"]`)?.focus({ preventScroll: true });

function editPage(page) {
  const start = { title: page.title, body: page.body };
  library.edit = { id: page.id, ...start, start, revision: page.revision, newer: null, looked: false, error: "" };
  Object.assign(library, { versions: false, version: 0 });
  redraw();
  focusKeyOnScreen("page-text");
}

async function cancelEdit() {
  if (!await dropEdit()) return;
  redraw();
  focusKeyOnScreen("Edit");
  await SCREENS.pages.load();
}

async function savePage() {
  const { edit } = library;
  const { id, title, body, revision } = edit;
  try {
    await invoke("save_page", { id, title, body, revision });
  } catch (error) {
    const newer = await invoke("read_page", { id }).catch(() => null);
    // The core refuses a text that started from an old version. The person's text stays in the boxes.
    Object.assign(edit, newer && newer.revision > revision ? { newer, looked: false, error: "" } : { error: String(error) });
    redraw();
    return focusKeyOnScreen(edit.newer ? "Show the new version" : "page-text");
  }
  library.edit = null;
  await SCREENS.pages.load();
  redraw();
  focusKeyOnScreen("Edit");
  toast("Page saved");
}

function editorParts(edit) {
  const field = (key, box) => { box.addEventListener("input", () => { edit[key] = box.value; }); return box; };
  const title = field("title", element("input", { type: "text", maxLength: 120, value: edit.title, dataset: { key: "page-name" } }));
  const text = field("body", element("textarea", { className: edit.looked ? "short" : "", value: edit.body, dataset: { key: "page-text" } }));
  const look = () => { Object.assign(edit, { looked: true, revision: edit.newer.revision }); redraw(); focusKeyOnScreen("Save"); };
  const buttons = element("div", { className: "screen-acts" }, screenButton("Cancel", cancelEdit), screenButton("Save", savePage, "default"));
  return [
    element("header", { className: "screen-head" }, element("h1", { tabIndex: -1 }, "Edit page"), buttons),
    edit.newer ? element("div", { className: "banner", role: "alert" }, icon("alert"),
      element("p", {}, edit.looked ? "The new version is below. Save keeps your text and puts the new version in Versions." : "This page changed while you wrote. Your text is still here."),
      edit.looked ? "" : screenButton("Show the new version", look)) : "",
    edit.error ? element("p", { className: "field-error", role: "alert" }, edit.error) : "",
    element("label", { className: "field" }, element("span", {}, "Title"), title),
    element("label", { className: "field" }, element("span", {}, "Text, in Markdown"), text),
    ...(edit.looked ? [element("h2", {}, "New version"), element("p", { className: "muted" }, [edit.newer.title, pageMeta(edit.newer)].join(" · ")), pageBody(edit.newer)] : [])];
}

async function deletePage(page) {
  if (!await confirmSheet(`Delete “${page.title}”?`, "Crewdy deletes this page and its versions. You cannot undo this.", "Delete")) return;
  try { await invoke("delete_page", { id: page.id }); } catch (error) { return toast(String(error)); }
  toast("Page deleted");
  await openLibrary();
}

async function restoreVersion(page, old) {
  if (!await runCommand("save_page", { id: page.id, title: old.title, body: old.body, revision: page.revision })) return;
  Object.assign(library, { versions: false, version: 0 });
  redraw();
  focusKeyOnScreen("Versions");
  toast(`Version ${old.revision} is back`);
}

function versionList(page, versions, shown) {
  const rows = versions.map((version) => {
    const now = version.revision === page.revision;
    const row = lineButton(`version-${version.revision}`, element("span", { className: "number" }, String(version.revision)), version.title, now ? `${timeLabel(version.updated)} · Now` : timeLabel(version.updated),
      () => { library.version = now ? 0 : version.revision; redraw(); });
    if (version.revision === shown.revision) row.setAttribute("aria-current", "true");
    return row;
  });
  return element("div", { className: "card lines versions", role: "group", ariaLabel: "Versions" }, ...rows);
}

function readerParts(page) {
  const versions = library.versions && listOf("page_versions", page.id);
  const old = versions && versions.find((version) => version.revision === library.version && version.revision !== page.revision);
  const shown = old || page;
  const body = pageBody(shown);
  const toggle = screenButton("Versions", () => { Object.assign(library, { versions: !library.versions, version: 0 }); redraw(); SCREENS.pages.load(); });
  toggle.ariaExpanded = String(library.versions);
  return [
    backToList(),
    screenHead(shown.title, element("div", { className: "screen-acts" },
      screenButton("Edit", () => editPage(page)), toggle,
      screenButton("Copy", () => copyText(shown.body).then((copied) => copied && toast("Page copied"))),
      screenButton("Delete…", () => deletePage(page), "danger-text"))),
    element("p", { className: "muted" }, pageMeta(shown)),
    versions ? versionList(page, versions, shown) : "",
    old ? element("div", { className: "banner info" }, icon("clock"), element("p", {}, `This is version ${old.revision}. The page has a newer one.`),
      screenButton("Restore", () => restoreVersion(page, old))) : "",
    body, ...(old ? [] : commentParts(page, body))];
}

function renderPages(box) {
  if (library.filter !== DELETED && !pageOf(library.filter)) library.filter = "";
  const { id, edit } = library;
  const page = id && lists.get(listName("read_page", id));
  const all = lists.get(listName("list_pages", ""));
  const signature = JSON.stringify(["pages", new Date().toDateString(), names(), edit ? [edit.id, edit.newer?.revision, edit.looked, edit.error]
    : id ? [page?.json, lists.get(listName("page_comments", id))?.json, library.versions && [library.version, lists.get(listName("page_versions", id))?.json]] : [all?.json, library.filter]]);
  const parts = () => (edit ? editorParts(edit) : id ? (page?.list ? readerParts(page.list) : [backToList(), element("p", { className: "tab-empty" }, "Loading…")])
    : all?.list ? libraryParts(all.list) : [element("p", { className: "tab-empty" }, "Loading…")]);
  drawChanged(box, signature, () => [element("div", { className: "screen-in" }, ...parts())]);
}

// Escape goes one step back: out of the editor, the versions, or the page. WebKit gives a clicked button no focus, so the
// key can come from the body.
document.addEventListener("keydown", (event) => {
  if (event.key !== "Escape" || event.isComposing || screen !== "pages" || event.target.closest("dialog, .popover")) return;
  if (library.edit) return cancelEdit();
  if (library.versions) { Object.assign(library, { versions: false, version: 0 }); redraw(); return focusKeyOnScreen("Versions"); }
  if (library.id) return openLibrary();
});

const SCREENS = {
  tasks: { render: renderTasks, load: () => Promise.all([loadTasks(), loadIdeas()]) },
  pages: { render: renderPages, load: loadPagesScreen },
};
