// Work that a bot suggests, bots that a bot made, comments on a page, answers to a part of a reply, and the rules while the
// person is away. The shared helpers are in app.js, which loads last. So only the functions here use app.js.

const IDEAS_PANES = {
  Approvals: { body: () => approvalsSection() },
};

// Ideas: a bot suggests work once a day, and the person starts it in Tasks.
const isIdea = (turn) => turn.origin === "idea";
const loadIdeas = () => loadList("list_ideas", "", {});
// The bots that look for ideas now, because the person pressed "Ask now".
const lookingFor = new Set();

function ideaCard(idea) {
  const key = `idea-${idea.id}`;
  const start = async () => {
    try { await invoke("start_idea", { id: idea.id }); } catch (error) { return toast(String(error)); }
    await openPage(idea.bot);
  };
  const drop = async () => {
    const index = indexOfTask(key);
    if (await runCommand("drop_idea", { id: idea.id })) focusNear(index);
  };
  const act = (label, run, tone) => {
    const button = screenButton(label, run, tone);
    button.ariaLabel = `${label}: ${idea.title}`;
    return button;
  };
  return element("div", { className: "card item task work-idea", role: "group", ariaLabel: idea.title, dataset: { key } },
    whoLine({ bot: idea.bot, chat: idea.bot }, idea.created),
    element("p", { className: "item-text item-name" }, idea.title),
    element("p", { className: "item-text" }, idea.why),
    element("pre", { className: "idea-prompt", tabIndex: 0, ariaLabel: "The exact prompt" }, idea.prompt),
    element("div", { className: "idea-acts" }, act("Not now", drop), act("Start", start, "default")));
}

function ideaLine(turn, speaker) {
  return element("p", { className: "asked-line idea-line", title: turn.prompt }, icon("asked"), element("span", {}, `You started an idea of ${speaker.name}: ${turn.prompt}`));
}

async function askForIdeas(assistant) {
  lookingFor.add(assistant.id);
  redraw();
  let count;
  try { count = await invoke("ask_for_ideas", { bot: assistant.id }); } catch (error) { toast(String(error)); }
  lookingFor.delete(assistant.id);
  redraw();
  if (count === undefined) return;
  toast(count ? `${assistant.name} has ${countOf(count, "idea")} for you in Tasks` : `${assistant.name} has no new idea`);
}

function ideasGroup(assistant) {
  const on = element("input", { type: "checkbox", role: "switch", className: "switch", checked: assistant.suggests, dataset: { key: "suggests" } });
  on.addEventListener("change", () => runCommand("set_suggests", { bot: assistant.id, on: on.checked }));
  const looks = lookingFor.has(assistant.id);
  const now = linkButton(looks ? "Looking for ideas…" : "Ask now", () => askForIdeas(assistant), looks ? "" : `Ask ${assistant.name} for ideas now`);
  now.disabled = looks;
  return group("ideas", "Ideas", true, assistant.suggests ? "Once a day" : "Off",
    element("div", { className: "card" },
      element("label", { className: "row" }, element("span", {}, "Suggest work once a day"), on),
      element("p", { className: "row-note muted" }, `After 9:00, ${assistant.name} looks at its chat and pages, and puts up to 3 ideas in Tasks. It changes nothing. This uses your plan.`),
      assistant.suggests ? now : ""));
}

// The bots that a turn made and that are still in the crew. The gateway gives the ID of the new bot in its answer.
const madeBots = (turn) => (turn.calls ?? []).filter((call) => call.name === "create_bot" && call.status === "done")
  .map((call) => botOf(call.output.match(/^Made the bot .+? \((bot-[^)\s]+)\)/)?.[1])).filter(Boolean);

function madeBotCard(bot) {
  const open = element("button", { type: "button", className: "push", ariaLabel: `Open ${bot.name}`, dataset: { key: `made-${bot.id}` } }, "Open");
  open.addEventListener("click", () => openPage(bot.id));
  return element("div", { className: "card made-bot", role: "group", ariaLabel: `New bot ${bot.name}` }, avatar(bot),
    element("div", { className: "made-text" }, element("p", { className: "item-name" }, bot.name), element("p", { className: "muted" }, bot.role)), open);
}

// Quotes: a part of a page or of an answer that the person selected.

// The letters of a box with no spaces, each with its place. A selection and a page break lines in different places, so
// Crewdy looks for a quote with no spaces.
function lettersOf(box) {
  const found = { text: "", nodes: [], places: [] };
  const words = document.createTreeWalker(box, NodeFilter.SHOW_TEXT);
  while (words.nextNode()) {
    const node = words.currentNode;
    // The head of a code block belongs to Crewdy and not to the text.
    if (node.parentElement.closest(".code-head")) continue;
    for (let place = 0; place < node.data.length; place += 1) {
      if (!node.data[place].trim()) continue;
      found.text += node.data[place];
      found.nodes.push(node);
      found.places.push(place);
    }
  }
  return found;
}

const withoutSpaces = (text) => text.replaceAll(/\s+/g, "");

// The selected text of a box, with a new line between its blocks.
function selectedText(box, range) {
  let text = "";
  let block = null;
  const parts = document.createTreeWalker(box, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
  while (parts.nextNode()) {
    const node = parts.currentNode;
    if (!range.intersectsNode(node)) continue;
    if (node.nodeName === "BR") text += "\n";
    if (node.nodeType !== Node.TEXT_NODE || node.parentElement.closest(".code-head")) continue;
    const part = node.data.slice(node === range.startContainer ? range.startOffset : 0, node === range.endContainer ? range.endOffset : undefined);
    const own = node.parentElement.closest("li, p, h3, h4, pre, blockquote");
    if (part.trim() && block && own !== block) text += "\n";
    if (part.trim()) block = own;
    text += part;
  }
  return text.trim();
}

const QUOTABLE = ".message.them:not(.live) .reply, .page-body";

// The box and the text that the person selected, or null. A selection over two messages is no quote.
function selected() {
  const selection = window.getSelection();
  if (!selection.rangeCount || selection.isCollapsed) return null;
  const range = selection.getRangeAt(0);
  const around = range.commonAncestorContainer;
  const top = around.nodeType === Node.ELEMENT_NODE ? around : around.parentElement;
  const inside = top.closest(QUOTABLE);
  // The end of a selection can be at the start of the next block, with no letter of it.
  const boxes = inside ? [inside] : [...top.querySelectorAll(`${QUOTABLE}, .bubble`)].filter((box) => range.intersectsNode(box) && selectedText(box, range));
  if (boxes.length !== 1 || !boxes[0].matches(QUOTABLE)) return null;
  const text = selectedText(boxes[0], range);
  return text ? { box: boxes[0], range, text } : null;
}

const picker = { node: document.getElementById("pick"), pick: null };

function quoteAction({ box }) {
  if (box.dataset.commentOn) return ["Comment", commentOn];
  return box.closest("#messages") ? ["Reply to this", replyTo] : null;
}

function placePicker() {
  const { node, pick } = picker;
  if (!pick) return;
  const line = pick.range.getClientRects()[0];
  const view = pick.box.closest("#messages, #screen")?.getBoundingClientRect();
  // The first line of the selection can be outside of the part of the page that shows.
  node.hidden = !line || !view || line.bottom < view.top || line.top > view.bottom;
  if (node.hidden) return;
  const above = line.top - node.offsetHeight - 6;
  const left = line.left + line.width / 2 - node.offsetWidth / 2;
  node.style.top = `${above < view.top ? line.bottom + 6 : above}px`;
  node.style.left = `${Math.min(Math.max(8, left), window.innerWidth - node.offsetWidth - 8)}px`;
}

function showPicker() {
  const pick = selected();
  const action = pick && quoteAction(pick);
  picker.pick = action ? pick : null;
  picker.node.hidden = !action;
  if (!action) return;
  picker.node.textContent = action[0];
  placePicker();
}

function hidePicker() {
  picker.pick = null;
  picker.node.hidden = true;
}

// The button comes when the selection is complete, and leaves with it.
document.addEventListener("pointerup", (event) => { if (event.target !== picker.node) setTimeout(showPicker); });
document.addEventListener("keyup", (event) => { if (event.shiftKey || event.key === "Shift") showPicker(); });
document.addEventListener("selectionchange", () => { if (picker.pick && window.getSelection().isCollapsed) hidePicker(); });
document.addEventListener("scroll", placePicker, { capture: true, passive: true });
window.addEventListener("resize", placePicker);
// A press on a button can take the selection away before the click.
picker.node.addEventListener("pointerdown", (event) => event.preventDefault());
picker.node.addEventListener("mousedown", (event) => event.preventDefault());
picker.node.addEventListener("click", () => {
  const { pick } = picker;
  hidePicker();
  if (pick) quoteAction(pick)[1](pick);
});

// Puts the part as a quote in the text box, below what is there. In a group the bot of the answer gets the prompt.
function replyTo({ box, text }) {
  const assistant = currentChat();
  const turn = historyOf(assistant).find((item) => String(item.id) === box.closest(".turn").dataset.turn);
  const prompt = promptBox();
  const quote = text.split("\n").map((line) => `> ${line}`).join("\n");
  const typed = prompt.value.trimEnd();
  prompt.value = `${typed ? `${typed}\n\n` : ""}${quote}\n\n${typed ? "" : mentionFor(assistant, speakerOf(assistant, turn))}`;
  prompt.dispatchEvent(new Event("input", { bubbles: true }));
  prompt.focus();
  prompt.setSelectionRange(prompt.value.length, prompt.value.length);
  prompt.scrollTop = prompt.scrollHeight;
}

const withoutQuotes = (prompt) => prompt.split("\n").filter((line) => !line.startsWith(">")).join("\n").trim();

// The text of a prompt, with its quote lines as a quote.
function bubbleParts(prompt) {
  const parts = [];
  for (const line of prompt.split("\n")) {
    const quoted = /^> ?/.test(line);
    const text = quoted ? line.replace(/^> ?/, "") : line;
    if (parts.at(-1)?.quoted === quoted) parts.at(-1).lines.push(text);
    else parts.push({ quoted, lines: [text] });
  }
  if (!parts.some((part) => part.quoted)) return [prompt];
  return parts.map(({ quoted, lines }) => ({ quoted, text: quoted ? lines.join("\n") : lines.join("\n").trim() })).filter((part) => part.text)
    .map(({ quoted, text }) => element("span", { className: quoted ? "bubble-quote" : "bubble-text" }, text));
}

// Comments: what the person writes about a part of a page. The bot of the page gets it as a prompt.
const loadComments = (page) => loadList("page_comments", page, { page });
const QUOTE_LIMIT = 1000;
const commentSheet = {
  dialog: document.getElementById("comment"), quote: document.getElementById("comment-quote"), text: document.getElementById("comment-text"),
  error: document.getElementById("comment-error"), send: document.getElementById("comment-send"), about: null,
};

function commentError(text) {
  commentSheet.error.textContent = text;
  commentSheet.error.hidden = !text;
}

function commentOn({ box, range, text }) {
  if (text.length > QUOTE_LIMIT) return toast("Select a shorter part of the page, up to 1,000 characters");
  const page = listOf("read_page", Number(box.dataset.commentOn));
  // The page can have the same words more than once, so the comment says which ones.
  const before = document.createRange();
  before.setStart(box, 0);
  before.setEnd(range.startContainer, range.startOffset);
  const start = withoutSpaces(selectedText(box, before)).length;
  const letters = lettersOf(box).text;
  let place = 0;
  for (let at = letters.indexOf(withoutSpaces(text)); at >= 0 && at < start; at = letters.indexOf(withoutSpaces(text), at + 1)) place += 1;
  commentSheet.about = { page: page.id, bot: page.bot, quote: text, place };
  commentSheet.quote.textContent = text;
  document.getElementById("comment-label").textContent = `What do you want to tell ${nameOf(page.bot)}?`;
  commentSheet.text.value = "";
  commentError("");
  commentSheet.dialog.showModal();
  commentSheet.text.focus();
}

commentSheet.text.addEventListener("input", () => commentError(""));
document.getElementById("comment-cancel").addEventListener("click", () => commentSheet.dialog.close());
document.getElementById("comment-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const { page, bot, quote, place } = commentSheet.about;
  if (!commentSheet.text.value.trim()) { commentError("Write your comment first"); return commentSheet.text.focus(); }
  commentSheet.send.disabled = true;
  try {
    await invoke("comment_page", { page, quote, place, text: commentSheet.text.value });
  } catch (error) {
    return commentError(String(error));
  } finally {
    commentSheet.send.disabled = false;
  }
  commentSheet.dialog.close();
  toast(`${nameOf(bot)} has your comment`);
  await loadComments(page);
});

// Marks the words of a comment on its page. Returns false when the page does not have them any more.
function markQuote(box, comment) {
  const { text, nodes, places } = lettersOf(box);
  const quote = withoutSpaces(comment.quote);
  let at = -1;
  for (let left = comment.place; left >= 0; left -= 1) {
    const next = text.indexOf(quote, at + 1);
    if (next < 0) break;
    at = next;
  }
  if (at < 0) return false;
  const last = at + quote.length - 1;
  for (const node of new Set(nodes.slice(at, last + 1))) {
    const from = node === nodes[at] ? places[at] : 0;
    const to = node === nodes[last] ? places[last] + 1 : node.data.length;
    const words = node.splitText(from);
    words.splitText(to - from);
    const mark = element("mark", { className: "comment-mark", title: comment.text, dataset: { comment: String(comment.id) } });
    words.replaceWith(mark);
    mark.append(words);
  }
  return true;
}

const COMMENT_STATES = { sent: "Sent", answered: "Answered", failed: "Not answered", gone: "Its message is not in the chat any more" };

function commentCard(comment, box) {
  const marked = markQuote(box, comment);
  const key = `comment-${comment.id}`;
  const show = () => {
    const marks = [...box.querySelectorAll(`[data-comment="${comment.id}"]`)];
    marks[0].scrollIntoView({ block: "center" });
    for (const mark of marks) mark.classList.add("found");
    setTimeout(() => { for (const mark of marks) mark.classList.remove("found"); }, FOUND_MS);
  };
  const quote = element(marked ? "button" : "p", { className: "comment-quote", ...(marked ? { type: "button", title: "Show it on the page" } : {}), dataset: { key: `${key}-quote` } }, comment.quote);
  if (marked) quote.addEventListener("click", show);
  const remove = async () => {
    const index = indexOfTask(key);
    if (await runCommand("delete_comment", { id: comment.id })) focusNear(index);
  };
  const link = comment.state === "answered" ? "Open answer" : "Open chat";
  return element("div", { className: "card item task comment", role: "group", ariaLabel: `Comment: ${comment.text}`, dataset: { key } },
    quote,
    marked ? "" : element("p", { className: "muted" }, "The text changed"),
    element("p", { className: "item-text" }, comment.text),
    element("div", { className: "item-acts" },
      element("span", { className: `comment-state ${comment.state}` }, COMMENT_STATES[comment.state]),
      comment.state === "gone" ? "" : linkButton(link, () => openMessage(comment.chat, comment.turn), `${link}: ${comment.text}`),
      linkButton("Remove", remove, `Remove the comment: ${comment.text}`)));
}

// The comments below a page, and their marks in its text.
function commentParts(page, box) {
  if (page.bot) box.dataset.commentOn = String(page.id);
  const comments = listOf("page_comments", page.id) ?? [];
  if (!comments.length) return [];
  box.addEventListener("click", (event) => {
    const mark = event.target.closest(".comment-mark");
    if (!mark || event.target.closest("a") || !window.getSelection().isCollapsed) return;
    const card = screenBox.querySelector(`[data-key="comment-${mark.dataset.comment}"]`);
    card.scrollIntoView({ block: "center" });
    card.querySelector("button").focus({ preventScroll: true });
  });
  return [element("h2", {}, "Comments"), element("div", { className: "task-list" }, ...comments.map((comment) => commentCard(comment, box)))];
}

// Away: the person leaves the computer, and one card says what happened when they are back.
const setAway = (on) => runCommand("set_away", { on });

function awayParts() {
  if (view.away) {
    return [element("div", { className: "retry-bar" }, element("div", { className: "text" }, element("p", {}, "You are away. Your bots go on with their work.")),
      screenButton("I am back", () => setAway(false)))];
  }
  const { finished } = view.back;
  const waits = view.needs ? [lineButton("back-needs", icon("alert"), view.needs === 1 ? "1 thing waits for you" : `${view.needs} things wait for you`, "Open tasks", () => openTaskList())] : [];
  const done = finished.map(({ turn, chat, bot, title, failed }) =>
    lineButton(`back-${turn}`, avatar(botOf(bot) ?? {}, "small"), title, failed ? "Failed" : "Finished", () => openMessage(chat, turn)));
  const close = element("button", { type: "button", className: "act", title: "Close", ariaLabel: "Close", dataset: { key: "back-close" } }, icon("close"));
  close.addEventListener("click", () => runCommand("close_back", {}));
  return [element("div", { className: "back-card", role: "group", ariaLabel: "While you were away" },
    element("div", { className: "back-head" }, element("p", { className: "item-name" }, "While you were away"), close),
    element("div", { className: "back-lines" }, ...waits, ...done, ...(waits.length || done.length ? [] : [element("p", { className: "muted" }, "Nothing waits for you now")])))];
}

function renderAway() {
  document.getElementById("away-item").textContent = view.away ? "I am back" : "I am away";
  const box = document.getElementById("away");
  box.hidden = !view.away && !view.back;
  drawChanged(box, JSON.stringify([view.away, view.back, view.back && view.needs, view.back && names()]), () => (box.hidden ? [] : awayParts()));
}

const AWAY_RULES = [["same", "Same rules"], ["stricter", "Stricter"]];

function approvalsSection() {
  const { stricter_away: stricter } = settingsSheet.values;
  return [
    setting("While I am away", popup("While I am away", AWAY_RULES, stricter ? "stricter" : "same", (value) => saveSettings({ stricter_away: value === "stricter" })),
      "You are away while the screen is locked, or after you pick “I am away” in the Crewdy menu."),
    element("p", { className: "setting muted" }, "With Stricter, your “always allow” rules ask too, a question waits up to 12 hours in place of 30 minutes, and a bot cannot start new scheduled work."),
    element("p", { className: "setting muted" }, "Money, passwords, deletes, and messages ask you each time with both choices.")];
}
