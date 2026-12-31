// The message that a bot wants to send through an app, on its approval card. The person can change the text before it goes
// out, and "Send" sends exactly what the card shows. The shared helpers are in app.js, which loads last. So only the
// functions here use app.js.

// What the person typed on each card, by approval ID, so a redraw never takes it away. `whole` has the texts with nothing
// hidden, after the person asked to see them.
const cardDrafts = new Map();

function cardDraft(approval) {
  for (const id of cardDrafts.keys()) if (!view.approvals.some((item) => item.id === id)) cardDrafts.delete(id);
  if (!cardDrafts.has(approval.id)) cardDrafts.set(approval.id, { typed: {}, whole: null, error: "" });
  return cardDrafts.get(approval.id);
}

// What a card shows besides its approval. The chat draws the card again when this changes.
function approvalKey(approval) {
  const draft = cardDrafts.get(approval.id);
  return JSON.stringify([approval.id, approval.warnings, draft?.error, Boolean(draft?.whole)]);
}

// The texts that differ from the message of the bot. The core changes only these.
function changesOf(approval) {
  const { typed, whole } = cardDraft(approval);
  return Object.fromEntries(approval.fields.filter(({ name, value }) => Object.hasOwn(typed, name) && typed[name] !== (whole?.[name] ?? value)).map(({ name }) => [name, typed[name]]));
}

async function showWhole(approval, name) {
  try {
    const fields = await invoke("approval_fields", { id: approval.id });
    cardDraft(approval).whole = Object.fromEntries(fields.map((field) => [field.name, field.value]));
  } catch (error) {
    return toast(String(error));
  }
  redraw();
  [...document.querySelectorAll("[data-key]")].find((node) => node.dataset.key === `${approval.id}-field-${name}`)?.focus();
}

const LONG_FIELDS = ["body", "text", "message", "content", "html"];

function draftField(approval, { name, value, fixed, hidden }) {
  const label = element("span", {}, appToolLabel(name));
  const draft = cardDraft(approval);
  const isClosed = hidden && !draft.whole;
  if (fixed || isClosed) {
    return element("div", { className: "field draft-fixed" }, label, element("p", {}, value),
      isClosed && !fixed ? linkButton("Show and edit", () => showWhole(approval, name), `Show and edit ${appToolLabel(name)}`) : "");
  }
  const text = draft.typed[name] ?? draft.whole?.[name] ?? value;
  const lines = text.split("\n").reduce((sum, line) => sum + Math.max(1, Math.ceil(line.length / 80)), 0);
  const props = { value: text, spellcheck: true, dataset: { key: `${approval.id}-field-${name}` } };
  const box = LONG_FIELDS.includes(name.toLowerCase()) || lines > 1 ? element("textarea", { ...props, rows: Math.min(12, Math.max(3, lines)) })
    : element("input", { type: "text", autocomplete: "off", ...props });
  box.addEventListener("input", () => { draft.typed[name] = box.value; });
  return element("label", { className: "field" }, label, box);
}

function draftFields(approval) {
  const { error } = cardDraft(approval);
  return element("div", { className: "draft" }, ...approval.fields.map((field) => draftField(approval, field)),
    error ? element("p", { className: "field-error", role: "alert" }, error) : "");
}
