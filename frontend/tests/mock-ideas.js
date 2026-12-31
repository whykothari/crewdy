// Ideas, comments, and the rules while the person is away. It follows ideas.rs, comments.rs, and away.rs.
let ideas = [];
let comments = [];
window.mockIdea = (change) => {
  ideas.unshift({ id: (lastId += 1), bot: "NOVA", title: "", why: "", prompt: "", created: now(), ...change });
  mockEmit("changed");
  return ideas[0].id;
};
window.mockBack = (back) => { Object.assign(views, { away: false, back: back && { since: now() - 3600, finished: [], ...back } }); mockEmit("changed"); };
const takeIdea = (id) => {
  const idea = ideas.find((item) => item.id === id);
  if (!idea) throw "This idea is not here any more";
  ideas = ideas.filter((item) => item !== idea);
  return idea;
};
const COMMENT_STATUS = { done: "answered", failed: "failed", interrupted: "failed" };
Object.assign(commands, {
  list_ideas: () => structuredClone(ideas),
  set_suggests: ({ bot: id, on }) => { bot(id).suggests = on; },
  ask_for_ideas: async ({ bot: id }) => {
    await wait(window.mockAskMs ?? 20);
    if (window.mockAskError) throw window.mockAskError;
    mockIdea({ bot: id, title: "Plan the week", why: "You asked for this on two Mondays", prompt: "Make my plan for the week" });
    return 1;
  },
  start_idea: ({ id }) => {
    const idea = takeIdea(id);
    queueTurn(idea.bot, { bot: idea.bot, prompt: idea.prompt, origin: "idea" });
    mockEmit("changed");
    return turnsOf(idea.bot).at(-1).id;
  },
  drop_idea: ({ id }) => { takeIdea(id); },
  page_comments: ({ page }) => comments.filter((comment) => comment.page === page).map((comment) => {
    const turn = turnsOf(comment.chat).find((item) => item.id === comment.turn);
    return { ...comment, state: turn ? COMMENT_STATUS[turn.status] ?? "sent" : "gone" };
  }),
  comment_page: ({ page, quote, place, text }) => {
    if (window.mockCommentError) throw window.mockCommentError;
    const { bot: owner } = pageById(page);
    const quoted = quote.split("\n").map((line) => `> ${line}`).join("\n");
    queueTurn(owner, { bot: owner, prompt: `Comment on page ${page}:\n\n${quoted}\n\n${text.trim()}` });
    comments.push({ id: (lastId += 1), page, quote, place, text: text.trim(), chat: owner, turn: turnsOf(owner).at(-1).id, created: now() });
    mockEmit("changed");
    return lastId;
  },
  delete_comment: ({ id }) => { comments = comments.filter((comment) => comment.id !== id); },
  set_away: ({ on }) => { views.away = on; },
  close_back: () => { views.back = null; },
});
const sendAsBefore = commands.send_prompt;
commands.send_prompt = (args) => { views.away = false; return sendAsBefore(args); };
