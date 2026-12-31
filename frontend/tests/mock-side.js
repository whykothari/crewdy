// Side chats, and the messages that the person can change on the approval card. It follows side.rs, drafts.rs, and calls.rs.
let sides = 0;
const asidesOf = (chat) => Object.keys(views.history).filter((id) => id.startsWith(`${chat}~side~`));
const deleteChat = commands.delete_chat;
const decideApproval = commands.decide_approval;
const drafts = {};
Object.assign(commands, {
  ask_side: ({ chat, side, text }) => {
    if (window.mockSideError) throw window.mockSideError;
    const id = side ?? `${chat}~side~${(sides += 1)}`;
    queueTurn(id, { bot: leadOf(chat), prompt: text.trim(), origin: "side" });
    mockEmit("changed");
    return id;
  },
  list_side_chats: ({ chat }) => asidesOf(chat).map((id) => ({ id, title: turnsOf(id)[0].prompt, time: turnsOf(id)[0].time, turns: turnsOf(id).length })).reverse(),
  delete_side_chat: ({ id }) => { delete views.history[id]; },
  delete_chat: ({ bot: id }) => { for (const side of asidesOf(id)) delete views.history[side]; return deleteChat({ bot: id }); },
  approval_fields: ({ id }) => structuredClone(drafts[id]),
  decide_approval: ({ id, decision, changes }) => {
    const approval = views.approvals.find((item) => item.id === id);
    const [empty] = Object.entries(changes ?? {}).find(([, text]) => !text.trim()) ?? [];
    if (empty) throw `${empty}: This cannot be empty`;
    if (/4111/.test(changes?.body) && !approval.warnings.length) {
      approval.warnings = ["Card number that ends in 1111"];
      throw "Your text has a private detail. Look at the warning, then send it again.";
    }
    return decideApproval({ id, decision });
  },
});
// A bot wants to send a message through an app. `whole` has the texts with nothing hidden.
window.mockDraft = (chat, input, { whole = {}, ...change } = {}) => {
  const fields = Object.entries(input).map(([name, value]) => ({ name, value: String(value), fixed: typeof value !== "string", hidden: name in whole }));
  mockAsk(chat, Object.entries(input).map(([name, value]) => `${name}: ${value}`).join("\n"), { tool: "mail__send_message", title: "Mail: send message", sensitive: "message", fields, ...change });
  Object.assign(openTurn(chat).calls.at(-1), { name: "mail__send_message", input: JSON.stringify(input) });
  drafts[views.approvals.at(-1).id] = fields.map((field) => ({ ...field, value: whole[field.name] ?? field.value, hidden: false }));
};
