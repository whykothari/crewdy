// Reminders, quiet runs, a message that the person changes before it goes out, and side chats, with the fake bridge.
import assert from "node:assert/strict";
import { ask, focused, invoked, openPane, shot, tab, test, width } from "./page-kit.mjs";

const newRoutine = async (page, kind) => {
  await page.click("text=New routine…");
  if (kind) await page.selectOption("#routine-kind select", { label: kind });
};
const openMenu = async (page, item) => { await page.click("#chat-menu"); await page.click(`#bot-menu >> text=${item}`); };
const asideTurns = (page) => page.$$eval("#aside-messages .turn", (nodes) => nodes.map((node) => [node.querySelector(".bubble")?.textContent, node.querySelector(".reply:not(.waiting)")?.textContent]));
const askAside = async (page, text) => { await page.fill("#aside-prompt", text); await page.press("#aside-prompt", "Enter"); };
const sideId = (page) => page.evaluate(() => Object.keys(mockState().history).filter((id) => id.includes("~side~")).at(-1));
const send = (card) => card.getByRole("button", { name: "Send", exact: true }).click();
const DRAFT = { to: "sam@example.com", subject: "Friday", priority: 2, body: "Hi Sam,\ncan we meet on Friday?" };
const mail = (page, change = {}) => page.evaluate(([input, more]) => {
  mockState().history.NOVA.push({ time: Math.floor(Date.now() / 1000), prompt: "Ask Sam for a meeting" });
  mockDraft("NOVA", input, more);
}, [DRAFT, change]);

await test("the person makes a reminder in the routine sheet, and an old one goes under Done", async (page) => {
  await tab(page, "Routines");
  await newRoutine(page, "Reminder");
  assert.equal(await page.isVisible("#routine-name"), false);
  assert.equal(await page.isVisible("#routine-quiet"), false);
  assert.equal(await page.isVisible("#routine-when select"), false, "a reminder has only a date");
  assert.match(await page.textContent("#routine-text"), /^Once: (Today|Tomorrow) /, "it starts at the next hour");
  await page.click("#routine >> text=Save");
  assert.equal(await page.textContent("#routine-error"), "Type what to remind you about");
  await page.fill("#routine-instruction", "Call Sam about Friday");
  await page.fill("#routine-when [type=date]", "2020-01-02");
  assert.equal(await page.textContent("#routine-text"), "Choose a later time");
  await page.click("#routine >> text=Save");
  assert.equal(await page.textContent("#routine-error"), "Choose a later time");
  await page.fill("#routine-when [type=date]", "2031-01-02");
  await page.fill("#routine-when [type=time]", "09:30");
  await shot(page, "reminder-sheet");
  await page.click("#routine >> text=Save");
  await page.waitForSelector(".item-name >> text=Call Sam about Friday");
  const [{ routine }] = await invoked(page, "save_routine");
  assert.deepEqual([routine.kind, routine.at, routine.schedule, routine.level, routine.on], ["reminder", "2031-01-02 09:30", "", "notice", true]);
  assert.match(await page.textContent(".item"), /Reminder · Show a notice.*Jan 2, 2031/);
  assert.equal(await page.locator(".item >> text=Run now").count(), 0, "a reminder starts no bot");
  await page.evaluate(() => {
    __TAURI__.core.invoke("save_routine", { routine: { id: 0, bot: "NOVA", name: "Water the plants", instruction: "Water the plants", schedule: "", at: "2026-01-02 09:30", on: false, kind: "reminder", level: "info", last: 1767346200, status: "done" } }).then(() => mockEmit("changed"));
  });
  await page.click('[data-group="routines-done"] summary');
  const over = page.locator('[data-group="routines-done"] .item');
  assert.equal(await over.locator("[role=switch]").count(), 0);
  await page.mouse.move(700, 600);
  await shot(page, "reminders");
  // A later date starts it again.
  await over.locator("text=Edit").click();
  await page.fill("#routine-when [type=date]", "2031-03-04");
  await page.click("#routine >> text=Save");
  await page.waitForFunction(() => !document.querySelector('[data-group="routines-done"]'));
  assert.equal((await invoked(page, "save_routine")).at(-1).routine.on, true);
});

await test("work with one date that did not end well is not under Done", async (page) => {
  await page.evaluate(async () => {
    const once = (name, change) => __TAURI__.core.invoke("save_routine", { routine: { id: 0, bot: "NOVA", name, instruction: "Go", schedule: "", at: "2026-01-02 09:30", on: false, kind: "routine", last: 1767346200, ...change } });
    await once("Good", { status: "done" });
    await once("Nothing new", { status: "quiet" });
    await once("Broken", { status: "failed" });
    await once("Cut off", { status: "interrupted" });
    await once("At work", { status: "working" });
    await once("Switched off", { status: "", last: 0 });
  });
  await tab(page, "Routines");
  await page.waitForSelector('[data-group="routines-done"]');
  const card = (name) => page.locator(".item", { hasText: name });
  for (const name of ["Broken", "Cut off"]) assert.equal(await card(name).locator(".problem").textContent(), "Did not finish");
  assert.match(await card("At work").textContent(), /Working/);
  assert.match(await card("Switched off").textContent(), /Did not run/);
  assert.deepEqual(await page.locator('[data-group="routines-done"] .item-name').allTextContents(), ["Good", "Nothing new"]);
  await shot(page, "routines-unfinished");
});

await test("a routine runs once at a date, and has the switch for a quiet run", async (page) => {
  await tab(page, "Routines");
  await newRoutine(page);
  assert.equal(await page.isChecked("#routine-quiet"), true);
  await page.fill("#routine-name", "Trip list");
  await page.fill("#routine-instruction", "Make my packing list");
  await page.selectOption("#routine-when select", { label: "Once" });
  await page.fill("#routine-when [type=date]", "2031-01-02");
  await page.fill("#routine-when [type=time]", "18:00");
  await page.uncheck("#routine-quiet");
  await shot(page, "routine-once");
  await page.click("#routine >> text=Save");
  await page.waitForSelector(".item-name >> text=Trip list");
  const { routine } = (await invoked(page, "save_routine")).at(-1);
  assert.deepEqual([routine.at, routine.schedule, routine.quiet], ["2031-01-02 18:00", "", false]);
  // Back to a schedule.
  await page.click(".item >> text=Edit");
  assert.equal(await page.isChecked("#routine-quiet"), false);
  await page.selectOption("#routine-when select", { label: "Every day" });
  await page.click("#routine >> text=Save");
  await page.waitForSelector(".item >> text=Every day at");
  assert.equal((await invoked(page, "save_routine")).at(-1).routine.at, "");
  // Only a plain routine has the date and the switch.
  await newRoutine(page, "Morning brief");
  assert.equal(await page.isVisible("#routine-quiet"), false);
  assert.equal(await page.locator("#routine-when option >> text=Once").count(), 0);
});

await test("a reminder that a bot made has Undo in the chat, and comes as a message of the bot", async (page) => {
  const id = await page.evaluate(async () => {
    const at = "2031-01-02 17:00";
    const made = await __TAURI__.core.invoke("save_routine", { routine: { id: 0, bot: "NOVA", name: "Call Sam", instruction: "Call Sam", schedule: "", at, on: true, kind: "reminder", level: "notice" } });
    mockState().history.NOVA.push({ time: Math.floor(Date.now() / 1000), prompt: "Remind me at 5 to call Sam" });
    mockTool("NOVA", { name: "create_reminder", input: JSON.stringify({ text: "Call Sam", at }), output: `Made reminder ${made} for ${at}.`, status: "done" });
    mockReply("NOVA", "I will remind you at 5.");
    return made;
  });
  await page.waitForSelector(".call-name >> text=Set a reminder");
  assert.match(await page.textContent(".call-input"), /^Call Sam, .*Jan 2, 2031/);
  await shot(page, "reminder-undo");
  await page.click(".call-line >> text=Undo");
  await page.waitForFunction(() => !document.querySelector(".call-line"));
  assert.deepEqual(await invoked(page, "delete_routine"), [{ id }]);
  await page.evaluate(async () => {
    const made = await __TAURI__.core.invoke("save_routine", { routine: { id: 0, bot: "NOVA", name: "Tea", instruction: "Drink some tea", schedule: "", at: "2026-01-02 09:30", on: false, kind: "reminder", level: "notice" } });
    mockReply("NOVA", "Drink some tea", [], { origin: `routine:${made}` });
  });
  await page.click('#profile [data-key="tab-Routines"]');
  await page.waitForSelector(".turn:last-child .routine-line >> text=Reminder");
});

await test("a card shows who gets the message at the top, also when the person cannot change it", async (page) => {
  await mail(page);
  await page.evaluate(() => {
    Object.assign(mockState().approvals[0].fields[0], { value: '[{"email":"sam@example.com"}]', fixed: true });
    mockEmit("changed");
  });
  const card = page.locator(".approval");
  await card.locator(".draft-fixed >> text=sam@example.com").waitFor();
  assert.deepEqual(await card.locator(".field > span").allTextContents(), ["To", "Subject", "Body", "Priority"]);
  assert.equal(await card.locator(".is-short").count(), 1, "only the priority is small");
  assert.equal(await card.locator(".default").count(), 0, "a step that sends something has no button that stands out");
});

await test("the person changes a message on its card, and Send sends only what is different", async (page) => {
  await mail(page);
  const card = page.locator(".approval");
  assert.deepEqual(await card.locator(".field > span").allTextContents(), ["To", "Subject", "Body", "Priority"]);
  assert.equal(await card.locator(".draft-fixed p").textContent(), "2");
  assert.equal(await card.locator("text=Allow once").count(), 0);
  await card.getByLabel("Subject").fill("Monday");
  await card.getByLabel("Body").fill("");
  // A redraw keeps the text and the focus.
  await page.evaluate(() => { mockState().approvals[0].warnings = ["Email address"]; mockEmit("changed"); });
  await card.locator(".approval-warnings").waitFor();
  assert.equal(await card.getByLabel("Subject").inputValue(), "Monday");
  await shot(page, "message-card");
  await send(card);
  await card.locator(".field-error >> text=body: This cannot be empty").waitFor();
  await card.getByLabel("Body").fill("Can we meet on Monday?");
  await send(card);
  await card.waitFor({ state: "detached" });
  assert.deepEqual((await invoked(page, "decide_approval")).at(-1).changes, { subject: "Monday", body: "Can we meet on Monday?" });
});

await test("a hidden detail opens on a click, a new one needs a second click, and Refuse sends no change", async (page) => {
  await mail(page, { whole: { body: "Use 5500 0000 0000 0004" }, warnings: ["Card number that ends in 0004"] });
  const card = page.locator(".approval");
  assert.equal(await card.getByLabel("Body", { exact: true }).count(), 0);
  await card.locator("text=Show and edit").click();
  assert.equal(await card.getByLabel("Body", { exact: true }).inputValue(), "Use 5500 0000 0000 0004");
  await card.getByRole("button", { name: "Refuse" }).click();
  await card.waitFor({ state: "detached" });
  assert.deepEqual((await invoked(page, "decide_approval"))[0], { id: (await invoked(page, "approval_fields"))[0].id, decision: "refuse" });
  await mail(page);
  await card.getByLabel("Body").fill("My card is 4111 1111 1111 1111");
  await send(card);
  await card.locator(".approval-warnings >> text=Card number that ends in 1111").waitFor();
  await send(card);
  await card.waitFor({ state: "detached" });
});

await test("typed text stays when the bot asks again in the same turn, and goes with the turn", async (page) => {
  await mail(page);
  const card = page.locator(".approval");
  await card.getByLabel("Body").fill("Can we meet on Monday?");
  const again = () => page.evaluate((input) => {
    mockState().approvals.length = 0;
    mockEmit("changed");
    return new Promise((resolve) => setTimeout(resolve, 100)).then(() => mockDraft("NOVA", input));
  }, DRAFT);
  await again();
  await page.waitForFunction(() => document.querySelector(".approval textarea")?.value === "Can we meet on Monday?");
  await page.evaluate(() => { mockState().approvals.length = 0; mockReply("NOVA", "I sent nothing."); });
  await card.waitFor({ state: "detached" });
  await mail(page);
  assert.equal(await card.getByLabel("Body").inputValue(), DRAFT.body);
});

await test("Tasks has the same message card", async (page) => {
  await mail(page);
  await page.click("#open-tasks");
  const card = page.locator(".approval.task");
  await card.getByLabel("Subject").fill("Monday");
  await send(card);
  await card.waitFor({ state: "detached" });
  assert.deepEqual((await invoked(page, "decide_approval"))[0].changes, { subject: "Monday" });
});

await test("/btw opens a side chat that answers beside the main chat", async (page) => {
  await page.fill("#prompt", "/b");
  await page.waitForSelector("#suggest >> text=btw");
  await page.press("#prompt", "Enter");
  assert.equal(await page.inputValue("#prompt"), "/btw ");
  await ask(page, "/btw What is a visa?");
  await page.waitForSelector("#aside-messages .bubble >> text=What is a visa?");
  assert.equal(await page.inputValue("#prompt"), "");
  assert.equal(await page.isVisible("#profile"), false);
  assert.deepEqual(await invoked(page, "send_prompt"), []);
  assert.deepEqual((await invoked(page, "ask_side"))[0], { chat: "NOVA", side: null, text: "What is a visa?" });
  assert.equal(await focused(page), "aside-prompt");
  const id = await sideId(page);
  await page.evaluate((chat) => mockStream(chat, "A visa is"), id);
  await page.waitForSelector("#aside-messages .live >> text=A visa is");
  assert.equal(await page.isVisible("#aside-stop"), true);
  await page.evaluate((chat) => mockReply(chat, "A visa is a **permit** to enter a country.\n\nMost take 10 days."), id);
  await page.waitForSelector("#aside-messages .reply >> text=Most take 10 days.");
  assert.match(await page.textContent("#announcer"), /^Nova answered on the side: A visa is/);
  await askAside(page, "And for Japan?");
  await page.waitForFunction(() => document.querySelectorAll("#aside-messages .turn").length === 2);
  assert.equal((await invoked(page, "ask_side"))[1].side, id);
  await page.evaluate((chat) => mockReply(chat, "You need none for 90 days."), id);
  await page.waitForSelector("#aside-messages .reply >> text=You need none");
  await shot(page, "side-chat");
  assert.equal(await page.locator("#messages >> text=visa").count(), 0);
  // An answer goes in the text box of the main chat as a quote.
  await page.fill("#prompt", "Look at this:");
  await page.locator("#aside-messages .to-main").last().click();
  assert.equal(await page.inputValue("#prompt"), "Look at this:\n\n> You need none for 90 days.\n\n");
  assert.equal(await focused(page), "prompt");
  await page.click("#aside-close");
  assert.equal(await page.isVisible("#aside"), false);
  assert.equal(await page.isVisible("#profile"), true);
});

await test("a skill of the person with the name btw goes first", async (page) => {
  await page.evaluate(() => __TAURI__.core.invoke("save_skill", { skill: { name: "btw", description: "My own notes", text: "Write it down", bots: [], on: true } }));
  await ask(page, "/btw Buy milk");
  await page.waitForSelector("#messages .bubble.you >> text=/btw Buy milk");
  assert.deepEqual(await invoked(page, "ask_side"), []);
  await page.fill("#prompt", "/bt");
  await page.waitForSelector("#suggest >> text=My own notes");
  assert.equal(await page.locator("#suggest >> text=Ask on the side").count(), 0);
});

await test("old side chats open and go away from the chat menu", async (page) => {
  await openMenu(page, "Ask on the side");
  assert.match(await page.textContent("#aside-messages"), /^Nova knows this chat so far/);
  assert.equal(await page.isVisible("#aside-new"), false);
  await askAside(page, "First question");
  await page.waitForSelector("#aside-messages .bubble");
  await page.evaluate((chat) => mockReply(chat, "First answer"), await sideId(page));
  await page.click("#aside-new");
  await askAside(page, "Second question");
  await page.waitForSelector("#aside-messages .bubble >> text=Second question");
  await page.keyboard.press("Escape");
  assert.equal(await page.isVisible("#aside"), false);
  assert.equal(await focused(page), "prompt");
  await openMenu(page, "Past side chats");
  await page.waitForSelector(".aside-title >> text=First question");
  assert.deepEqual(await page.locator(".aside-title").allTextContents(), ["Second question", "First question"]);
  assert.equal(await page.isVisible("#aside-composer"), false);
  await shot(page, "side-chats");
  await page.locator("#aside-messages .item").first().locator("text=Delete").click();
  assert.match(await page.textContent("#confirm"), /Delete this side chat\?.*“Second question”/s);
  await page.click("#confirm-ok");
  await page.waitForFunction(() => document.querySelectorAll(".aside-title").length === 1);
  await page.click(".aside-title");
  await page.waitForSelector("#aside-messages .reply >> text=First answer");
  assert.deepEqual(await asideTurns(page), [["First question", "First answer"]]);
  // The panel stays with its chat.
  await page.click("nav >> text=Grok");
  await page.waitForFunction(() => document.getElementById("title").textContent === "Grok");
  assert.equal(await page.isVisible("#aside"), false);
  await page.click("nav >> text=Nova");
  await page.waitForSelector("#aside-messages .reply >> text=First answer");
  // The details button brings the details back.
  await page.click("#details-toggle");
  assert.deepEqual([await page.isVisible("#aside"), await page.isVisible("#profile")], [false, true]);
});

await test("an approval of a side chat shows in the panel, and the bar and the notice open it", async (page) => {
  await ask(page, "/btw List my files");
  await page.waitForSelector("#aside-messages .bubble");
  const id = await sideId(page);
  await page.evaluate((chat) => mockAsk(chat, "ls"), id);
  await page.waitForSelector("#aside-messages .approval");
  assert.equal(await page.isVisible("#needs-bar"), false);
  await page.click("#aside-close");
  await page.waitForSelector("#needs-bar >> text=Nova waits for your approval");
  await page.click("#needs-bar");
  await page.click("#aside-messages .approval >> text=Allow once");
  await page.waitForFunction(() => !document.querySelector(".approval"));
  // A notice shows only when the panel does not have the answer.
  await page.evaluate((chat) => mockEmit("notice", { chat, title: "Nova answered on the side", text: "Two files", level: "info" }), id);
  assert.equal(await page.locator(".notice").count(), 0);
  await page.click("#aside-close");
  await page.evaluate((chat) => mockEmit("notice", { chat, title: "Nova answered on the side", text: "Two files", level: "info" }), id);
  await page.click(".notice-text");
  await page.waitForSelector("#aside-messages .bubble >> text=List my files");
  await page.evaluate((chat) => mockFail(chat, "The agent stopped"), id);
  await page.waitForSelector("#aside-messages .turn-error >> text=The agent stopped");
  await shot(page, "side-failed");
  await page.click("#aside-messages .turn-error >> text=Try again");
  await page.waitForFunction(() => document.querySelectorAll("#aside-messages .turn").length === 2);
  await page.click("#aside-stop");
  await page.waitForSelector("#aside-messages .turn-error >> text=Try again");
});

const narrow = async (page) => {
  const chat = await width(page, ".chat");
  await ask(page, "/btw What is a visa?");
  await page.waitForSelector("#aside-messages .bubble");
  assert.equal(await width(page, ".chat"), chat, "the panel lies over the chat");
  await page.evaluate((id) => mockReply(id, "A permit."), await sideId(page));
  await shot(page, "side-small");
  await page.click("#aside-messages .to-main");
  assert.equal(await page.isVisible("#aside"), false, "the text box is under the panel");
  assert.equal(await page.inputValue("#prompt"), "> A permit.\n\n");
};
narrow.size = { width: 760, height: 560 };
await test("in a small window the side chat lies over the chat", narrow);

const night = async (page) => {
  await mail(page, { warnings: ["Email address"] });
  await page.waitForSelector(".approval .field");
  await openMenu(page, "Ask on the side");
  await askAside(page, "Is Sam free on Friday?");
  await page.evaluate((id) => mockReply(id, "Yes, from 2 to 4."), await sideId(page));
  await page.waitForSelector("#aside-messages .to-main");
  await shot(page, "side-dark");
};
night.size = { width: 1180, height: 720 };
night.scheme = "dark";
await test("the message card and the side chat in the dark", night);

await test("a found message of a side chat opens in the panel", async (page) => {
  await ask(page, "/btw What is a visa?");
  await page.waitForSelector("#aside-messages .bubble");
  const id = await sideId(page);
  await page.evaluate((chat) => mockReply(chat, "A permit."), id);
  await page.click("#aside-close");
  await page.evaluate((chat) => openMessage(chat, mockState().history[chat][0].id), id);
  await page.waitForSelector("#aside-messages .turn.found");
  await openPane(page, "General");
});
