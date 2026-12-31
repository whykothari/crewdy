// Side chats: a short question beside the main chat of a bot or a group. The panel has the place of the details. The shared
// helpers are in app.js, which loads last. So only the functions here use app.js, and side.js names its parts "aside",
// because "side" is the sidebar there.

// The ID of a side chat starts with the ID of its main chat.
const mainOf = (chat) => chat.split("~side~")[0];
const isAside = (chat) => mainOf(chat) !== chat;

// `main` is the chat that the panel belongs to, and is empty with no panel. No `id` is a side chat with no question yet.
// `old` shows the list of the side chats.
const aside = { main: "", id: "", old: false, turns: [], full: true, sending: false, asked: 0, rows: new Map(), stick: true, frame: 0 };
const asideOpen = () => Boolean(aside.main) && view?.page === aside.main && !screen;
// True for each chat that the person sees now.
const showsChat = (chat) => !screen && (chat === view?.page || (asideOpen() && !aside.old && chat === aside.id));

const asidePrompt = () => document.getElementById("aside-prompt");

async function openAside(main, { id = "", old = false } = {}) {
  Object.assign(aside, { main, id, old, turns: [], full: true, stick: true });
  aside.rows.clear();
  redraw();
  (old ? document.getElementById("aside-close") : asidePrompt()).focus();
  await loadAside();
}

function closeAside() {
  const inside = document.getElementById("aside").contains(document.activeElement);
  aside.main = "";
  redraw();
  if (inside) promptBox().focus();
}

// Opens a main chat, or a side chat beside its main chat.
async function openChat(chat) {
  const main = mainOf(chat);
  if (!pageOf(main)) return;
  await openPage(main);
  if (isAside(chat) && !showsChat(chat)) await openAside(main, { id: chat });
}

const asideTurns = (before) => invoke("history_page", { chat: aside.id, ...(before ? { before } : {}) });

async function loadAside() {
  if (!aside.main) return;
  if (aside.old) {
    await loadList("list_side_chats", aside.main, { chat: aside.main });
    return;
  }
  if (!aside.id) return;
  const asked = (aside.asked += 1);
  let page;
  try { page = await asideTurns(); } catch (error) { return toast(String(error)); }
  while (press) await press;
  if (asked !== aside.asked) return;
  // The person deleted this side chat, or its main chat.
  if (!page.length) aside.id = "";
  const last = aside.turns.at(-1);
  const older = page.length < PAGE_SIZE ? [] : aside.turns.filter((turn) => turn.id < page[0].id);
  Object.assign(aside, { turns: [...older, ...page], full: page.length < PAGE_SIZE || (older.length > 0 && aside.full) });
  for (const turn of page) if (!isOpen(turn)) live.delete(turn.id);
  // The answer of an open question, for a screen reader.
  const now = page.find((turn) => turn.id === last?.id);
  if (isOpen(last) && now && !isOpen(now)) document.getElementById("announcer").textContent = `${nameOf(now.bot)} answered on the side: ${(now.answer || now.error).slice(0, HEARD_LIMIT)}`;
  redraw();
}

// Opens a side chat at one message, and loads older pages until the message is there.
async function openAsideMessage(chat, id) {
  await openChat(chat);
  while (aside.id === chat && !aside.full && aside.turns[0].id > id) if (!await olderAside()) return;
  if (aside.id !== chat) return;
  const node = aside.rows.get(id)?.node;
  if (!node) return toast("This message is not here any more");
  aside.stick = false;
  markFound(node);
}

async function olderAside() {
  const { id, turns } = aside;
  try {
    const older = await asideTurns(turns[0].id);
    if (id !== aside.id || aside.turns[0]?.id !== turns[0].id) return false;
    Object.assign(aside, { turns: [...older, ...aside.turns], full: older.length < PAGE_SIZE, stick: false });
    redraw();
    return true;
  } catch (error) {
    toast(String(error));
    return false;
  }
}

// The question after /btw in the text box of the main chat, or null for each other prompt.
const btwOf = (text) => text.match(/^\/btw(?:\s+([^]*))?$/i)?.[1] ?? (/^\/btw$/i.test(text) ? "" : null);
const BTW = { name: "btw", hint: "Ask on the side, while the main chat goes on" };

// Asks in the side chat on the panel, or in a new one with no ID. Returns false when the core gives an error.
async function askAside(main, id, text) {
  if (aside.sending || !text.trim()) return false;
  Object.assign(aside, { sending: true, stick: true });
  try {
    const asked = await invoke("ask_side", { chat: main, side: id || null, text });
    if (asked !== aside.id || aside.main !== main || aside.old) await openAside(main, { id: asked });
    else await loadAside();
    return true;
  } catch (error) {
    toast(String(error));
    return false;
  } finally {
    aside.sending = false;
  }
}

// A /btw line opens the panel with a side chat of its own. The line alone opens an empty one.
async function askBtw(main, text) {
  if (text.trim()) return askAside(main, "", text);
  await openAside(main);
  return true;
}

async function sendAside() {
  const box = asidePrompt();
  const text = box.value;
  if (!text.trim() || aside.sending) return;
  box.value = "";
  fitAside();
  if (!await askAside(aside.main, aside.id, text)) { box.value = text; fitAside(); }
}

function fitAside() {
  const box = asidePrompt();
  box.style.height = "auto";
  box.style.height = `${Math.min(box.scrollHeight, 160)}px`;
  document.getElementById("aside-send").disabled = !box.value.trim();
}

// The answer goes in the text box as a quote, because these are not the words of the person.
function toMainChat(text) {
  const box = promptBox();
  const quote = text.trim().split("\n").map((line) => `> ${line}`.trimEnd()).join("\n");
  if (document.body.classList.contains("details-auto")) closeAside();
  box.value = `${box.value.trim() ? `${box.value.trimEnd()}\n\n` : ""}${quote}\n\n`;
  box.focus();
  box.setSelectionRange(box.value.length, box.value.length);
  box.dispatchEvent(new Event("input", { bubbles: true }));
  box.scrollTop = box.scrollHeight;
}

async function deleteAside(item) {
  if (!await confirmSheet("Delete this side chat?", `Crewdy deletes “${item.title}” and its answers. The main chat stays. You cannot undo this.`, "Delete")) return;
  if (!await runCommand("delete_side_chat", { id: item.id })) return;
  await loadAside();
  document.getElementById("aside-close").focus();
}

function oldAsides(main) {
  const list = listOf("list_side_chats", main.id);
  if (!list) return [element("p", { className: "tab-empty" }, "Loading…")];
  if (!list.length) return [element("p", { className: "tab-empty" }, `No side chats yet. Type /btw and a question in the chat with ${main.name} to start one.`)];
  return list.map((item) => {
    const open = element("button", { type: "button", className: "aside-title clamp", dataset: { key: "open" } }, item.title);
    open.addEventListener("click", () => openAside(main.id, { id: item.id }));
    return element("div", { className: "card item", role: "group", ariaLabel: item.title, dataset: { key: item.id } }, open,
      element("p", { className: "muted" }, `${timeLabel(item.time)} · ${item.turns === 1 ? "1 question" : `${item.turns} questions`}`),
      element("div", { className: "item-acts" }, linkButton("Open", () => openAside(main.id, { id: item.id }), `Open ${item.title}`), linkButton("Delete", () => deleteAside(item), `Delete ${item.title}`)));
  });
}

function asideRow(speaker, turn, before, final) {
  if (!aside.rows.has(turn.id)) aside.rows.set(turn.id, { node: element("div", { className: "turn" }) });
  const row = Object.assign(aside.rows.get(turn.id), { turn });
  const approvals = isOpen(turn) ? view.approvals.filter((approval) => approval.exchange === turn.id) : [];
  const label = timeLabelFor(turn, before);
  const signature = JSON.stringify([isOpen(turn) ? { ...turn, answer: "" } : turn, final, label, speaker.name, final && agentFix(speaker), allCalls.has(turn.id), approvals.map(approvalKey), appNamesIn(turn)]);
  const actions = { resend: (text) => askAside(aside.main, aside.id, text), toMain: toMainChat };
  // A question with choices shows as text here, because its card would answer in the main chat.
  drawChanged(row.node, signature, () => turnParts(speaker, { ...turn, choices: [] }, { label, final, approvals, actions }));
  if (isOpen(turn)) showLive(row);
  return row.node;
}

// The last question did not get its answer.
function asideRetry(speaker, turn) {
  const again = element("button", { type: "button", className: "push" }, "Try again");
  again.addEventListener("click", async () => {
    again.disabled = true;
    aside.stick = true;
    try { await invoke("retry", { turn: turn.id }); } catch (error) { toast(String(error)); again.disabled = false; }
    await loadAside();
  });
  return [element("div", { className: "text" }, element("p", {}, `${speaker.name} did not finish this answer.`)), again];
}

function renderAside(main) {
  const open = asideOpen();
  const panel = document.getElementById("aside");
  document.body.classList.toggle("aside-open", open);
  panel.hidden = !open;
  document.getElementById("profile").hidden = open;
  if (!open) return;
  // The lead bot of a group answers.
  const speaker = isChat(main) ? botOf(main.bots[0]) ?? main : main;
  const box = document.getElementById("aside-messages");
  const last = aside.turns.at(-1);
  const bad = !aside.old && last && ENDED_BADLY.includes(last.status);
  document.getElementById("aside-title").textContent = aside.old ? "Old side chats" : "Side chat";
  document.getElementById("aside-list").hidden = aside.old;
  document.getElementById("aside-new").hidden = !aside.old && !aside.id;
  document.getElementById("aside-composer").hidden = aside.old;
  document.getElementById("aside-stop").hidden = !aside.turns.some(isOpen);
  document.getElementById("aside-stop").title = `Stop ${speaker.name}`;
  asidePrompt().placeholder = aside.id ? "Ask more" : `Ask ${speaker.name} on the side`;
  const retry = document.getElementById("aside-retry");
  retry.hidden = !bad;
  drawChanged(retry, bad ? `${last.id}|${last.status}|${speaker.name}` : "", () => (bad ? asideRetry(speaker, last) : []));
  fitAside();
  box.classList.toggle("is-list", aside.old);
  if (aside.old || !aside.turns.length) {
    const signature = JSON.stringify([aside.old, main.name, speaker.name, aside.id, new Date().toDateString(), aside.old && lists.get(listName("list_side_chats", main.id))?.json]);
    return drawChanged(box, signature, () => (aside.old ? oldAsides(main) : [element("p", { className: "tab-empty" },
      aside.id ? "Loading…" : `${speaker.name} knows this chat so far, and can answer while it works. Nothing from here goes in the main chat.`)]));
  }
  drawn.delete(box);
  const nodes = aside.turns.map((turn, index) => asideRow(speaker, turn, aside.turns[index - 1]?.time ?? 0, turn === last));
  if (!aside.full) nodes.unshift(box.querySelector(".aside-older") ?? Object.assign(linkButton("Show older messages", olderAside), { className: "link-button aside-older" }));
  const keep = box.scrollTop;
  if (nodes.length !== box.childNodes.length || nodes.some((node, index) => node !== box.childNodes[index])) keepFocus(box, () => box.replaceChildren(...nodes));
  box.scrollTop = aside.stick ? box.scrollHeight : keep;
}

// New words of an answer, with no redraw of the panel.
function streamAside() {
  aside.frame ||= requestAnimationFrame(() => {
    aside.frame = 0;
    const box = document.getElementById("aside-messages");
    for (const row of aside.rows.values()) if (isOpen(row.turn) && live.has(row.turn.id)) showLive(row);
    if (aside.stick) box.scrollTop = box.scrollHeight;
  });
}

document.getElementById("aside-close").addEventListener("click", () => closeAside());
document.getElementById("aside-new").addEventListener("click", () => openAside(aside.main));
document.getElementById("aside-list").addEventListener("click", () => openAside(aside.main, { old: true }));
document.getElementById("aside-stop").addEventListener("click", async () => {
  try { await invoke("stop_turn", { chat: aside.id }); } catch (error) { toast(String(error)); }
  await loadAside();
});
document.getElementById("aside-composer").addEventListener("submit", (event) => { event.preventDefault(); sendAside(); });
asidePrompt().addEventListener("input", fitAside);
asidePrompt().addEventListener("keydown", (event) => {
  if (event.key !== "Enter" || event.shiftKey || event.isComposing) return;
  event.preventDefault();
  sendAside();
});
document.getElementById("aside-messages").addEventListener("scroll", ({ target }) => { aside.stick = atEnd(target); });
document.getElementById("aside").addEventListener("keydown", (event) => {
  if (event.key !== "Escape" || event.isComposing) return;
  event.stopPropagation();
  closeAside();
});
