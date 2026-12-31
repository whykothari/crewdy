// Ideas, bots that a bot made, comments, answers to a part of a reply, and the rules while the person is away, with a fake bridge.
import assert from "node:assert/strict";
import { ask, focused, invoked, openPane, shot, test } from "./page-kit.mjs";

const add = (page, name, change) => page.evaluate(([make, args]) => window[make](args), [name, change]);
const openTasks = (page) => page.click("#open-tasks");
const texts = (page, selector) => page.$$eval(selector, (nodes) => nodes.map((node) => node.textContent));

// Selects words of a box, as a drag does, and ends with the pointer up.
const select = (page, selector, from, to = from) => page.evaluate(([box, first, last]) => {
  const words = document.createTreeWalker(document.querySelector(box), NodeFilter.SHOW_TEXT);
  const range = document.createRange();
  while (words.nextNode()) {
    const { data } = words.currentNode;
    if (range.collapsed && range.startOffset === 0 && range.startContainer === document && data.includes(first)) range.setStart(words.currentNode, data.indexOf(first));
    if (range.startContainer !== document && data.includes(last)) { range.setEnd(words.currentNode, data.lastIndexOf(last) + last.length); break; }
  }
  const selection = window.getSelection();
  selection.removeAllRanges();
  selection.addRange(range);
  document.body.dispatchEvent(new PointerEvent("pointerup", { bubbles: true }));
}, [selector, from, to]);

const PLAN = "# Lisbon\n\nFly on Friday morning. The hotel is near the river.\n\n- Day 1: walk in the **old town**\n- Day 2: the tile museum\n\nThe hotel is paid.\n\n```sh\necho hello\n```";
const openPlan = async (page) => {
  const id = await add(page, "mockPage", { title: "Trip to Lisbon", kind: "plan", body: PLAN });
  await page.click("#open-pages");
  await page.click(`[data-key="page-${id}"]`);
  await page.waitForSelector(".page-body");
  return id;
};
const comment = async (page, text) => {
  await page.click("#pick");
  await page.waitForSelector("#comment[open]");
  await page.fill("#comment-text", text);
  await page.click("#comment-send");
};

const IDEA = { title: "Check the return flight", why: "You asked for the price on Monday and on Thursday", prompt: "Look for a cheaper return flight from Lisbon on 14 May.\nTell me only when it is under 90 euros." };

await test("an idea shows its reason and its exact prompt, and Start sends it to the chat of its bot", async (page) => {
  await add(page, "mockIdea", { ...IDEA, bot: "GROK" });
  await openTasks(page);
  await page.waitForSelector("#screen h2 >> text=Ideas");
  assert.equal(await page.textContent(".idea-prompt"), IDEA.prompt);
  assert.match(await page.textContent(".work-idea"), /You asked for the price on Monday/);
  assert.equal(await page.isVisible("#needs-count"), false, "an idea does not call the person");
  await shot(page, "ideas-tasks");
  await page.click(".work-idea >> text=Start");
  await page.waitForSelector(".idea-line >> text=You started an idea of Grok");
  assert.equal(await page.textContent("#title"), "Grok");
  assert.equal(await page.locator(".bubble.you >> text=cheaper return").count(), 0, "these are not the words of the person");
  await shot(page, "ideas-started");
  await openTasks(page);
  await page.waitForSelector(".tab-empty");
});

await test("Not now takes an idea away, and the focus goes to the next one", async (page) => {
  await add(page, "mockIdea", { title: "Sort the notes", why: "They are long", prompt: "Sort my notes" });
  await add(page, "mockIdea", IDEA);
  await openTasks(page);
  await page.click(`[aria-label="Not now: ${IDEA.title}"]`);
  await page.waitForFunction(() => document.querySelectorAll(".work-idea").length === 1);
  assert.equal(await focused(page), "Not now");
  assert.equal((await invoked(page, "drop_idea")).length, 1);
  await page.click('[aria-label="Not now: Sort the notes"]');
  await page.waitForSelector(".tab-empty");
});

await test("the filter of Tasks also holds for ideas", async (page) => {
  await add(page, "mockIdea", IDEA);
  await add(page, "mockIdea", { bot: "GROK", title: "Sort the notes", why: "They are long", prompt: "Sort my notes" });
  await openTasks(page);
  await page.selectOption('[aria-label="Show from"]', "GROK");
  assert.deepEqual(await texts(page, ".work-idea .item-name"), ["Sort the notes"]);
});

await test("a bot suggests work only after the person turns it on", async (page) => {
  await page.click('[data-group="ideas"] summary');
  assert.match(await page.textContent('[data-group="ideas"]'), /Off.*uses your plan/);
  assert.equal(await page.locator('[data-group="ideas"] .link-button').count(), 0);
  await page.click("[data-key=suggests]");
  assert.deepEqual(await invoked(page, "set_suggests"), [{ bot: "NOVA", on: true }]);
  await page.evaluate(() => { window.mockAskMs = 300; });
  await page.click('[data-group="ideas"] >> text=Ask now');
  await page.waitForSelector('[data-group="ideas"] >> text=Looking for ideas…');
  await shot(page, "ideas-switch");
  await page.waitForSelector("#toast >> text=Nova has 1 idea for you in Tasks");
  await page.evaluate(() => { window.mockAskError = "Nova is signed out"; });
  await page.click('[data-group="ideas"] >> text=Ask now');
  await page.waitForSelector("#toast >> text=Nova is signed out");
  await page.waitForSelector('[data-group="ideas"] >> text=Ask now');
});

await test("a bot that a bot made has a card that opens it", async (page) => {
  await ask(page, "Make a bot for trips");
  await add(page, "mockIdea", IDEA);
  await page.evaluate(() => {
    const input = JSON.stringify({ name: "Miles", role: "Plans trips", instructions: "Ask for the dates first." });
    mockState().bots.push({ ...mockState().bots[1], id: "bot-12ab-0", name: "Miles", role: "Plans trips" });
    mockTool("NOVA", { name: "create_bot", input, output: "Made the bot Miles (bot-12ab-0). The chat shows a card", status: "done", who: "you" });
    mockReply("NOVA", "Miles is ready.");
  });
  await page.waitForSelector(".made-bot >> text=Plans trips");
  assert.match(await page.textContent(".calls"), /Make a new bot/);
  await page.click(".call summary");
  assert.match(await page.textContent(".call-body"), /Instructions\s*Ask for the dates first/);
  await shot(page, "ideas-made-bot");
  await page.click(".made-bot >> text=Open");
  await page.waitForFunction(() => document.getElementById("title").textContent === "Miles");
});

await test("a comment goes to the bot with the exact words, and the page marks them", async (page) => {
  const id = await openPlan(page);
  await select(page, ".page-body", "river.", "old town");
  assert.equal(await page.textContent("#pick"), "Comment");
  await page.waitForSelector("#pick:not([hidden])");
  await page.click("#pick");
  assert.equal(await page.textContent("#comment-quote"), "river.\nDay 1: walk in the old town");
  await page.click("#comment-send");
  await page.waitForSelector("#comment-error >> text=Write your comment first");
  await page.fill("#comment-text", "Can we see a castle too?");
  await shot(page, "ideas-comment-sheet");
  await page.click("#comment-send");
  await page.waitForSelector(".comment >> text=Sent");
  assert.deepEqual(await invoked(page, "comment_page"), [{ page: id, quote: "river.\nDay 1: walk in the old town", place: 0, text: "Can we see a castle too?" }]);
  assert.deepEqual(await texts(page, ".comment-mark"), ["river.", "Day 1: walk in the ", "old town"]);
  assert.equal(await page.isVisible("#pick"), false);
  await page.evaluate(() => mockReply("NOVA", "Yes, the castle fits on day 2."));
  await page.waitForSelector(".comment >> text=Answered");
  await shot(page, "ideas-comments");
  await page.click(".comment-mark >> nth=0");
  assert.match(await focused(page), /comment-\d+-quote/);
  await page.keyboard.press("Enter");
  await page.waitForSelector(".comment-mark.found");
  await page.click(".comment >> text=Open answer");
  await page.waitForSelector(".turn.found >> text=Yes, the castle fits on day 2.");
  assert.equal(await page.textContent(".turn.found .bubble-quote"), "river.\nDay 1: walk in the old town");
  await shot(page, "ideas-comment-answer");
});

await test("the same words later on the page get the mark in their own place", async (page) => {
  await openPlan(page);
  await page.evaluate(() => {
    const text = [...document.querySelectorAll(".page-body p")].at(-1).firstChild;
    window.getSelection().setBaseAndExtent(text, 0, text, "The hotel is".length);
    document.body.dispatchEvent(new PointerEvent("pointerup", { bubbles: true }));
  });
  await comment(page, "By whom?");
  await page.waitForSelector(".comment-mark");
  assert.equal(await page.$eval(".comment-mark", (mark) => mark.parentElement.textContent), "The hotel is paid.");
  assert.equal((await invoked(page, "comment_page"))[0].place, 1);
});

await test("a comment on words that are gone says so, and Remove takes it away", async (page) => {
  const id = await openPlan(page);
  await select(page, ".page-body", "tile museum");
  await comment(page, "When does it open?");
  await page.waitForSelector(".comment-mark");
  await page.evaluate((page) => mockPageChange(page, "Trip to Lisbon", "Only the beach."), id);
  await page.waitForSelector(".comment >> text=The text changed");
  assert.equal(await page.locator(".comment-mark").count(), 0);
  await page.evaluate(() => mockFail("NOVA", "The agent stopped"));
  await page.waitForSelector(".comment >> text=Not answered");
  await shot(page, "ideas-comment-changed");
  await page.click(".comment >> text=Remove");
  await page.waitForFunction(() => !document.querySelector(".comment"));
});

await test("an error keeps the comment, and a page of a deleted bot takes none", async (page) => {
  await openPlan(page);
  await page.evaluate(() => { window.mockCommentError = "Nova is not in your crew any more"; });
  await select(page, ".page-body", "tile museum");
  await comment(page, "Why?");
  await page.waitForSelector("#comment-error >> text=not in your crew");
  assert.equal(await page.inputValue("#comment-text"), "Why?");
  await page.click("#comment-cancel");
  await page.evaluate(() => { mockPage({ title: "Old", bot: "", body: "Some old words" }); });
  await page.click("[data-key=all-pages]");
  await page.click(".page-card:has-text('Old')");
  await page.waitForSelector(".page-body >> text=Some old words");
  await select(page, ".page-body", "old words");
  await page.waitForTimeout(100);
  assert.equal(await page.isVisible("#pick"), false);
});

await test("Reply to this puts the part of an answer in the text box as a quote", async (page) => {
  const reply = ".message.them.latest .reply";
  await select(page, reply, "design review at 10");
  assert.equal(await page.textContent("#pick"), "Reply to this");
  await shot(page, "ideas-reply-pick");
  await page.click("#pick");
  assert.equal(await page.inputValue("#prompt"), "> design review at 10\n\n");
  assert.equal(await focused(page), "prompt");
  await page.keyboard.type("Move it to 11");
  await shot(page, "ideas-reply-box");
  // The second part goes below the text that is there.
  await select(page, reply, "a call with Sam at 2");
  await page.click("#pick");
  assert.equal(await page.inputValue("#prompt"), "> design review at 10\n\nMove it to 11\n\n> a call with Sam at 2\n\n");
  await page.keyboard.type("Cancel it");
  await page.press("#prompt", "Enter");
  await page.waitForSelector(".bubble.you .bubble-quote >> text=design review at 10");
  assert.deepEqual(await texts(page, ".turn:last-child .bubble.you > span"), ["design review at 10", "Move it to 11", "a call with Sam at 2", "Cancel it"]);
  assert.match(await page.textContent('#assistants [data-bot="NOVA"]'), /Move it to 11\s+Cancel it/);
  await shot(page, "ideas-reply-sent");
});

await test("a selection over two messages, or of the person's own words, has no button", async (page) => {
  await select(page, ".bubble.you", "weather");
  await page.waitForTimeout(100);
  assert.equal(await page.isVisible("#pick"), false);
  await select(page, "#messages", "Sunny", "two meetings");
  await page.waitForTimeout(100);
  assert.equal(await page.isVisible("#pick"), false);
  await select(page, "#messages", "Sunny", "18 degrees");
  await page.waitForSelector("#pick:not([hidden])");
  await page.click("#prompt");
  await page.waitForSelector("#pick", { state: "hidden" });
});

await test("in a group the quote goes to the bot that said it", async (page) => {
  await page.evaluate(() => {
    const id = mockChat({ name: "Trip", bots: ["NOVA", "GROK"] });
    mockReply(id, "The museum is closed on Monday.", [], { bot: "GROK" });
    mockWake(id);
  });
  await page.waitForSelector(".reply >> text=The museum is closed");
  await select(page, "#messages .reply", "closed on Monday");
  await page.click("#pick");
  assert.equal(await page.inputValue("#prompt"), "> closed on Monday\n\n@Grok ");
});

await test("the person says that they are away in the corner menu, and that they are back", async (page) => {
  await page.click("#corner");
  await page.click("#corner-menu >> text=I am away");
  await page.waitForSelector("#away >> text=You are away");
  await shot(page, "ideas-away");
  await page.click("#corner");
  await page.waitForSelector("#corner-menu >> text=I am back");
  await page.keyboard.press("Escape");
  await openTasks(page);
  await page.click("#away >> text=I am back");
  await page.waitForSelector("#away", { state: "hidden" });
  assert.deepEqual(await invoked(page, "set_away"), [{ on: true }, { on: false }]);
});

await test("one card says what waits and what finished while the person was away", async (page) => {
  await page.evaluate(() => {
    mockTask({ bot: "GROK", title: "Which hotel?", state: "needs_input" });
    const [first, second] = mockState().history.NOVA;
    mockBack({ finished: [{ turn: second.id, chat: "NOVA", bot: "NOVA", title: second.prompt, failed: false }, { turn: first.id, chat: "NOVA", bot: "NOVA", title: first.prompt, failed: true }] });
  });
  await page.waitForSelector(".back-card >> text=1 thing waits for you");
  assert.deepEqual(await texts(page, ".back-lines .muted"), ["Open Tasks", "Finished", "Failed"]);
  await shot(page, "ideas-back");
  await page.click(".back-card >> text=What is the weather");
  await page.waitForSelector(".turn.found >> text=Sunny and 18 degrees");
  await page.click(".back-card >> text=1 thing waits for you");
  await page.waitForSelector("#screen .task >> text=Which hotel?");
  await page.click(".back-card [aria-label=Close]");
  await page.waitForSelector(".back-card", { state: "detached" });
});

await test("Settings has the rules while the person is away", async (page) => {
  await openPane(page, "Approvals");
  assert.equal(await page.$eval('[aria-label="While I am away"]', (node) => node.value), "same");
  await page.selectOption('[aria-label="While I am away"]', "stricter");
  assert.equal((await invoked(page, "set_settings"))[0].settings.stricter_away, true);
  await shot(page, "ideas-settings");
});

const looks = async (page) => {
  await page.evaluate(() => { mockIdea({ title: "Check the return flight", why: "You asked for the price twice", prompt: "Look for a cheaper return flight." }); mockState().away = true; mockEmit("changed"); });
  await openPlan(page);
  await select(page, ".page-body", "tile museum");
  await comment(page, "When does it open?");
  await page.waitForSelector(".comment-mark");
  await shot(page, "ideas-dark-page");
  await openTasks(page);
  await page.waitForSelector(".work-idea");
  await shot(page, "ideas-dark-tasks");
  await page.evaluate(() => mockBack({ finished: [{ turn: 1, chat: "NOVA", bot: "NOVA", title: "What is the weather", failed: false }] }));
  await page.click('#assistants [data-bot="NOVA"]');
  await page.waitForSelector(".back-card");
  await shot(page, "ideas-dark-chat");
};
looks.size = { width: 1180, height: 720 };
looks.scheme = "dark";
await test("the parts read well in the dark", looks);

const small = async (page) => {
  await page.evaluate(() => { mockIdea({ title: "Check the return flight", why: "You asked for the price twice", prompt: "Look for a cheaper return flight." }); mockBack({ finished: [{ turn: 1, chat: "NOVA", bot: "NOVA", title: "What is the weather in the town where I go next week", failed: false }] }); });
  await openTasks(page);
  await page.waitForSelector(".work-idea");
  const wide = await page.$eval("#screen", (node) => node.scrollWidth > node.clientWidth);
  assert.equal(wide, false);
  await shot(page, "ideas-small");
};
small.size = { width: 820, height: 560 };
small.scheme = "light";
await test("the parts fit in a small window", small);
