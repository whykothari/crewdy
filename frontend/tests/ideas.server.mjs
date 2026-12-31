// What a bot makes, the ideas of a bot, comments on its pages, and the rules while the person is away, against the real core.
import assert from "node:assert/strict";
import { act, allow, call, ended, openCrew, say, shot, test, tool, turns, typed, until } from "./server-kit.mjs";

const SKILL = { name: "week-plan", description: "Plans my week", instructions: "Ask for my three goals.\nThen make one page." };
const BOT = { name: "Miles", role: "Plans trips", instructions: "Ask for the dates first.\nShow three plans." };
const ROUND_BOT = (...lines) => ["You help with trips.", ...lines].join("\n");
const profile = (server, bot, ...lines) => call(server, "set_bot_profile", { bot, role: "", instructions: ROUND_BOT(...lines) });
const idea = (title, change) => ({ title, why: "You asked for this twice", prompt: `Do ${title}`, ...change });
const refused = async (server, bot, name, input, words) => {
  const { turn } = await act(server, bot, name, input);
  assert.match(turn.answer, words);
  assert.equal((await call(server, "view")).approvals.length, 0, "a refused call asks nothing");
};
const openNova = async (page) => {
  await page.click("#assistants .row:has-text('Nova'), #assistants .tile:has-text('Nova')");
  await page.waitForFunction(() => document.getElementById("title").textContent === "Nova");
};
const stricter = async (server) => call(server, "set_settings", { settings: { ...await call(server, "settings"), stricter_away: true } });

await test("a bot saves a skill after a yes, only for itself, and changes no skill that exists", async ({ page, server }) => {
  const [nova, rex] = await openCrew(page, server, "Nova", "Rex");
  await openNova(page);
  await typed(page, tool("create_skill", SKILL));
  await page.waitForSelector(".approval >> text=Save a skill");
  assert.equal(await page.textContent(".approval-detail"), `/week-plan\nPlans my week\nOnly Nova can run it at first.\n\n${SKILL.instructions}`);
  assert.deepEqual(await page.$$eval(".approval button", (n) => n.map((b) => b.textContent)), ["Refuse", "Allow once"], "there is no always");
  assert.deepEqual(await call(server, "list_skills"), [], "nothing is saved before the yes");
  await shot(page, "ideas-skill-card");
  await page.click(".approval >> text=Allow once");
  await page.waitForSelector(".reply >> text=Saved the skill week-plan");
  const [skill] = await call(server, "list_skills");
  assert.deepEqual([skill.name, skill.instructions, skill.bots, skill.on], ["week-plan", SKILL.instructions, [nova], true]);
  await assert.rejects(call(server, "send_prompt", { bot: rex, text: "/week-plan" }), /cannot use the skill/);
  await refused(server, rex, "create_skill", { ...SKILL, instructions: "Other" }, /exists already, and you cannot change it/);
  const { turn } = await act(server, nova, "create_skill", { ...SKILL, name: "other" }, "refuse");
  assert.equal(turn.status, "done");
  assert.equal((await call(server, "list_skills")).length, 1);
});

await test("a bot makes a bot after a yes, with strict limits, and the chat shows a card that opens it", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  await call(server, "add_memory", { text: "I like trains", bot: nova });
  await openNova(page);
  await typed(page, tool("create_bot", BOT));
  await page.waitForSelector(".approval >> text=Make a new bot");
  const detail = await page.textContent(".approval-detail");
  assert.match(detail, /^Miles\nRole: Plans trips\n/);
  assert.ok(detail.endsWith(BOT.instructions), detail);
  assert.equal((await call(server, "view")).bots.length, 1);
  await shot(page, "ideas-bot-card");
  await page.click(".approval >> text=Allow once");
  await page.waitForSelector(".made-bot >> text=Plans trips");
  await shot(page, "ideas-bot-made");
  const made = (await call(server, "view")).bots.find((bot) => bot.name === "Miles");
  assert.deepEqual([made.harness, made.sandbox], ["stub", "strict"]);
  assert.deepEqual(await call(server, "bot_profile", { bot: made.id }), { role: BOT.role, instructions: BOT.instructions });
  assert.deepEqual((await call(server, "list_memories", { bot: made.id })).map((memory) => memory.text), []);
  await page.click(".made-bot >> text=Open");
  await page.waitForSelector(".note-line >> text=Nova made this bot, and you said yes.");
  await refused(server, nova, "create_bot", BOT, /name/i);
});

await test("bots make five bots a day at most", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  for (const name of ["One", "Two", "Three", "Four", "Five"]) await act(server, nova, "create_bot", { ...BOT, name }, "once");
  assert.equal((await call(server, "view")).bots.length, 6);
  await refused(server, nova, "create_bot", BOT, /5 new bots in the last day/);
});

await test("a bot puts three ideas in Tasks, and the chat shows nothing of it", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  await openNova(page);
  await profile(server, nova, ...["Fares", "Hotels", "Maps", "Food"].map((title) => tool("suggest_work", idea(title))));
  await assert.rejects(call(server, "ask_for_ideas", { bot: nova }), /Turn on Suggest work first/);
  await page.click('[data-group="ideas"] summary');
  await page.click("[data-key=suggests]");
  await page.click('[data-group="ideas"] >> text=Ask now');
  await page.waitForSelector("#toast >> text=Nova has 3 ideas for you in Tasks");
  assert.deepEqual(await turns(server, nova), []);
  assert.match(await page.textContent(".messages"), /Nova/);
  await page.click("#open-tasks");
  await page.waitForSelector("#screen h2 >> text=Ideas");
  assert.deepEqual(await page.$$eval(".work-idea .item-name", (n) => n.map((b) => b.textContent)), ["Maps", "Hotels", "Fares"]);
  await shot(page, "ideas-list");
  await page.click('[aria-label="Not now: Maps"]');
  await page.waitForFunction(() => document.querySelectorAll(".work-idea").length === 2);
  // Another round brings what is new, and not the idea that got "Not now".
  await profile(server, nova, tool("suggest_work", idea("maps")), tool("suggest_work", idea("Food")));
  assert.equal(await call(server, "ask_for_ideas", { bot: nova }), 1);
  assert.deepEqual((await call(server, "list_ideas")).map((one) => one.title), ["Food", "Hotels", "Fares"]);
  const { bots: [view] } = await call(server, "view");
  assert.equal(view.suggests, true);
});

await test("the turn for ideas can read and can change nothing", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  await act(server, nova, "create_page", { title: "Trip", kind: "plan", body: "Fly" });
  const [plan] = await call(server, "list_pages", { bot: null });
  await call(server, "set_suggests", { bot: nova, on: true });
  await profile(server, nova,
    tool("read_page", { id: plan.id }), tool("list_pages", {}), tool("recall", { query: "trip" }),
    tool("update_page", { id: plan.id, title: "Trip", body: "Changed", revision: 1 }), tool("create_page", { title: "New", kind: "doc", body: "x" }),
    tool("create_routine", { name: "Fares", instruction: "Look", schedule: "0 9 * * *" }), tool("remember", { text: "I like trains", evidence: "I like trains" }),
    tool("create_skill", SKILL), tool("create_bot", BOT), tool("create_task", { title: "x" }), tool("notify_user", { text: "Hi", level: "urgent" }), "run touch notes.txt");
  assert.equal(await call(server, "ask_for_ideas", { bot: nova }), 0);
  const log = await call(server, "audit_page", { bot: nova, tool: null, before: null });
  const results = new Map(log.filter((row) => row.kind === "result").map((row) => [row.tool, row.result]));
  for (const name of ["read_page", "list_pages", "recall"]) assert.equal(results.get(name), "done", name);
  for (const name of ["update_page", "create_routine", "remember", "create_skill", "create_bot", "create_task", "notify_user", "Shell"]) assert.match(results.get(name), /^failed/, name);
  assert.deepEqual([(await call(server, "list_pages", { bot: null })).map((one) => [one.title, one.body]), await call(server, "list_routines", { bot: nova }), await call(server, "list_tasks"), await call(server, "list_skills")],
    [[["Trip", "Fly"]], [], [], []]);
  const { approvals, proposals, bots } = await call(server, "view");
  assert.deepEqual([approvals, proposals, bots.length], [[], [], 1]);
  // Outside of that turn a bot suggests nothing.
  await refused(server, nova, "suggest_work", idea("Fares"), /only when Crewdy asks you for ideas/);
});

await test("Start sends the exact prompt, and its words are not the words of the person", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  await call(server, "set_suggests", { bot: nova, on: true });
  const prompt = tool("remember", { text: "I like trains", evidence: "I like trains" });
  await profile(server, nova, tool("suggest_work", idea("Remember it", { prompt: `I like trains\n${prompt}` })));
  assert.equal(await call(server, "ask_for_ideas", { bot: nova }), 1);
  await page.click("#open-tasks");
  await page.click(".work-idea >> text=Start");
  await page.waitForSelector(".idea-line >> text=You started an idea of Nova: I like trains");
  const [turn] = await until(() => turns(server, nova), ended);
  assert.deepEqual([turn.origin, turn.prompt], ["idea", `I like trains\n${prompt}`]);
  assert.equal((await call(server, "list_memories", { bot: nova })).filter((memory) => memory.confirmed).length, 0);
  assert.deepEqual(await call(server, "list_ideas"), []);
  await shot(page, "ideas-start");
});

const openPlan = async (page) => {
  await page.click("#open-pages");
  await page.click(".page-card");
  await page.waitForSelector(".page-body");
};
const pick = (page, words) => page.evaluate((find) => {
  const text = [...document.querySelectorAll(".page-body p")].map((node) => node.firstChild).find((node) => node.data.includes(find));
  window.getSelection().setBaseAndExtent(text, text.data.indexOf(find), text, text.data.indexOf(find) + find.length);
  document.body.dispatchEvent(new PointerEvent("pointerup", { bubbles: true }));
}, words);

await test("a comment on a page reaches its bot, and the page keeps it with a link to the answer", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova", "Rex");
  await act(server, nova, "create_page", { title: "Trip", kind: "plan", body: "Fly on Friday.\n\nThe hotel is near the river." });
  const [plan] = await call(server, "list_pages", { bot: null });
  await openPlan(page);
  await pick(page, "near the river");
  await page.click("#pick");
  await page.fill("#comment-text", "How far is it?");
  await page.click("#comment-send");
  await page.waitForSelector(".comment >> text=Answered");
  assert.equal(await page.textContent(".comment-mark"), "near the river");
  await shot(page, "ideas-comment");
  await page.click(".comment >> text=Open answer");
  await page.waitForSelector(".turn.found .bubble-quote >> text=near the river");
  const turn = (await turns(server, nova)).at(-1);
  assert.deepEqual([turn.origin, turn.prompt], ["user", `Comment on page ${plan.id}:\n\n> near the river\n\nHow far is it?`]);
  // The bot does what the comment asks, and then the words are gone.
  await openPlan(page);
  await pick(page, "Friday");
  await page.click("#pick");
  await page.fill("#comment-text", tool("update_page", { id: plan.id, title: "Trip", body: "Fly on Monday.", revision: 1 }));
  await page.click("#comment-send");
  await page.waitForFunction(() => document.querySelector(".page-body")?.textContent === "Fly on Monday.");
  await page.waitForFunction(() => [...document.querySelectorAll(".comment")].filter((card) => card.textContent.includes("The text changed")).length === 2);
  const [first] = await call(server, "page_comments", { page: plan.id });
  await call(server, "delete_comment", { id: first.id });
  await page.waitForFunction(() => document.querySelectorAll(".comment").length === 1);
  await assert.rejects(call(server, "comment_page", { page: plan.id, quote: "x", place: 0, text: " " }), /characters for the comment/);
});

await test("Reply to this sends the quote, and a quoted name calls no other bot", async ({ page, server }) => {
  const [nova, rex] = await openCrew(page, server, "Nova", "Rex");
  const chat = await call(server, "save_chat", { chat: { kind: "group", name: "Trip", bots: [nova, rex] } });
  await call(server, "send_prompt", { bot: chat, text: "Say hello to @Rex" });
  await until(() => turns(server, chat), ended);
  await call(server, "open_page", { bot: chat });
  await page.waitForSelector(".message.latest .reply >> text=I am Rex");
  await page.evaluate(() => {
    const text = document.querySelector(".message.latest .reply p").firstChild;
    window.getSelection().selectAllChildren(text.parentElement);
    document.body.dispatchEvent(new PointerEvent("pointerup", { bubbles: true }));
  });
  await page.click("#pick");
  const quote = await page.inputValue("#prompt");
  assert.match(quote, /^> I am Rex, a test agent\. You said: .*@Rex\n\n@Rex $/s);
  await page.fill("#prompt", quote.replace(/@Rex $/, "Thank you"));
  await page.press("#prompt", "Enter");
  await page.waitForSelector(".bubble-quote >> text=I am Rex");
  const list = await until(() => turns(server, chat), (found) => found.length === 2 && ended(found));
  assert.equal(list[1].bot, nova, "the lead answers, because the person named no one");
});

const RUN = "run touch notes.txt";

await test("with the stricter rules an always allow rule asks while the person is away, and a question waits 12 hours", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  await openNova(page);
  await call(server, "send_prompt", { bot: nova, text: RUN });
  await allow(server, "always");
  await until(() => turns(server, nova), ended);
  assert.equal((await say(server, nova, RUN)).answer, "Done");
  // The same rules: away changes nothing. A routine works while the person is away.
  await call(server, "save_routine", { routine: { bot: nova, name: "Notes", instruction: RUN, schedule: "0 9 * * *", on: true } });
  const [routine] = await call(server, "list_routines", { bot: nova });
  const run = async () => { const { length } = await turns(server, nova); await call(server, "run_routine", { id: routine.id }); return length; };
  await call(server, "set_away", { on: true });
  let before = await run();
  await until(() => turns(server, nova), (list) => list.length > before && ended(list));
  await stricter(server);
  before = await run();
  // An approval starts with 30 minutes, and gets the 12 hours a moment later.
  const { approvals: [approval] } = await until(() => call(server, "view"), ({ approvals: [one] }) => one?.expires - one?.created > 3600);
  assert.equal(approval.expires - approval.created, 12 * 3600);
  await page.waitForSelector(".approval >> text=Expires in 12 h");
  await page.waitForSelector("#away >> text=You are away");
  await shot(page, "ideas-away-strict");
  await page.click("#away >> text=I am back");
  await page.waitForSelector(".back-card >> text=1 thing waits for you");
  await shot(page, "ideas-back-strict");
  await page.click(".approval >> text=Allow once");
  await until(() => turns(server, nova), (list) => list.length > before && ended(list));
  assert.equal((await say(server, nova, RUN)).answer, "Done", "the rule counts again");
});

await test("a bot starts no new scheduled work while the person is away", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  await stricter(server);
  const routine = { name: "Fares", instruction: "Look for flights", schedule: "0 9 * * *" };
  // The person asks for it and leaves before the bot comes to it.
  await call(server, "send_prompt", { bot: nova, text: RUN });
  await call(server, "send_prompt", { bot: nova, text: tool("create_routine", routine) });
  await call(server, "set_away", { on: true });
  await allow(server);
  const [, turn] = await until(() => turns(server, nova), (list) => list.length === 2 && ended(list));
  assert.match(turn.answer, /The person is away, so you cannot start new scheduled work now/);
  assert.deepEqual(await call(server, "list_routines", { bot: nova }), []);
  // The first prompt says that the person is back.
  await say(server, nova, "Hello");
  assert.equal((await call(server, "view")).away, false);
  const { approval } = await act(server, nova, "create_routine", routine, "once");
  assert.equal(approval.title, "Make a routine");
});

await test("the card names what finished while the person was away", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  await openNova(page);
  for (const [name, instruction] of [["Good", "The sun is out"], ["Bad", "fail"]]) await call(server, "save_routine", { routine: { bot: nova, name, instruction, schedule: "0 9 * * *", on: true } });
  await page.click("#corner");
  await page.click("#corner-menu >> text=I am away");
  await page.waitForSelector("#away >> text=You are away");
  for (const routine of await call(server, "list_routines", { bot: nova })) await call(server, "run_routine", { id: routine.id });
  await until(() => turns(server, nova), (list) => list.length === 2 && ended(list));
  await page.click("#away >> text=I am back");
  await page.waitForSelector(".back-card .line-button:has-text('Good') >> text=Finished");
  await page.waitForSelector(".back-card .line-button:has-text('Bad') >> text=Failed");
  await shot(page, "ideas-back");
  await page.click(".back-card >> text=Finished");
  await page.waitForSelector(".turn.found >> text=The sun is out");
  await page.click(".back-card [aria-label=Close]");
  await page.waitForSelector(".back-card", { state: "detached" });
  assert.equal((await call(server, "view")).back, null);
});
