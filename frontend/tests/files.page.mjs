// Files in a prompt, the files that a bot made, and the model of a bot, with the fake bridge.
import assert from "node:assert/strict";
import { ask, focused, inside, invoked, shot, tab, test } from "./page-kit.mjs";

const at = (size, scheme, body) => Object.assign(body, { size, scheme });
const text = (name, body) => ({ name, mimeType: "text/plain", buffer: Buffer.from(body) });
const pictureBytes = async (page, ...how) => Buffer.from((await page.evaluate((how) => mockPicture(...how), how)).split(",")[1], "base64");
const picture = async (page, name, ...how) => ({ name, mimeType: "image/png", buffer: await pictureBytes(page, ...how) });
const attach = (page, ...files) => page.setInputFiles("#attach-file", files);
const sent = async (page) => (await invoked(page, "send_prompt")).at(-1);
const names = (page, selector) => page.$$eval(selector, (nodes) => nodes.map((node) => node.title));
const loaded = (page, selector, count) => page.waitForFunction(([selector, count]) => {
  const all = [...document.querySelectorAll(selector)];
  return all.length === count && all.every((node) => node.complete && node.naturalWidth > 0);
}, [selector, count]);
// Puts files on the clipboard or in a drag, as the browser does.
const give = (page, target, type, files, data = {}) => page.evaluate(([target, type, files, data]) => {
  const transfer = new DataTransfer();
  for (const { name, mimeType, body } of files) transfer.items.add(new File([Uint8Array.from(atob(body), (c) => c.charCodeAt(0))], name, { type: mimeType }));
  for (const [kind, value] of Object.entries(data)) transfer.setData(kind, value);
  const Kind = type === "paste" ? ClipboardEvent : DragEvent;
  const event = new Kind(type, { bubbles: true, cancelable: true, [type === "paste" ? "clipboardData" : "dataTransfer"]: transfer });
  document.querySelector(target).dispatchEvent(event);
  return event.defaultPrevented;
}, [target, type, files.map(({ buffer, ...file }) => ({ ...file, body: buffer.toString("base64") })), data]);

await test("a picture and a PDF go with the prompt, and a small text goes in it", async (page) => {
  await attach(page, await picture(page, "sofa.png"), { name: "plan.pdf", mimeType: "application/pdf", buffer: Buffer.from("%PDF-1.7 tiny") }, text("notes.md", "Ship on Friday"));
  await loaded(page, ".attached-picture img", 1);
  await page.waitForFunction(() => !document.querySelector(".chip[aria-busy=true]"));
  assert.deepEqual(await page.$$eval(".chip-name", (nodes) => nodes.map((node) => node.textContent)), ["plan.pdf", "notes.md"]);
  await shot(page, "files-attached");
  await ask(page, "What is this?");
  await loaded(page, ".message.you .thumb img", 1);
  const { text: prompt, files } = await sent(page);
  assert.equal(prompt, "What is this?\n\nAttached file notes.md:\n```\nShip on Friday\n```");
  assert.equal(files.length, 2);
  assert.deepEqual(await names(page, ".message.you .file-chip"), ["attached/plan.pdf"]);
  assert.ok(await page.isHidden("#attachments"));
});

await test("a prompt can be only a file, and it goes again with its file", async (page) => {
  await attach(page, await picture(page, "sofa.png"));
  await loaded(page, ".attached-picture img", 1);
  assert.ok(await page.$eval("#voice", (node) => node.classList.contains("send")));
  await page.click("#voice");
  await page.waitForSelector(".message.you .thumb");
  assert.deepEqual([(await sent(page)).text, await page.locator(".turn:last-of-type .bubble.you").count()], ["", 0]);
  await page.evaluate(() => mockReply("NOVA", "A blue sofa."));
  await page.waitForSelector(".reply >> text=A blue sofa.");
  await page.locator(".message.you").last().hover();
  await page.locator('.message.you .act[title="Send again"]').last().click();
  await page.waitForFunction(() => calls.filter(([cmd]) => cmd === "send_prompt").length === 2);
  assert.ok((await sent(page)).again > 0);
  await page.waitForFunction(() => document.querySelectorAll(".message.you .thumb").length === 2);
  assert.match(await page.textContent("nav .row[data-bot=NOVA], nav .tile[data-bot=NOVA]"), /sofa\.png/);
});

await test("Return while a file loads sends the prompt when it is there", async (page) => {
  await page.evaluate(() => { window.mockSlowFile = new Promise((resolve) => { window.fileReady = resolve; }); });
  await attach(page, text("long.txt", "a".repeat(9000)));
  await page.waitForSelector(".chip[aria-busy=true]");
  await page.fill("#prompt", "Read it");
  await page.press("#prompt", "Enter");
  await page.press("#prompt", "Enter");
  assert.equal((await invoked(page, "send_prompt")).length, 0);
  await page.evaluate(() => fileReady());
  await page.waitForSelector(".message.you .file-chip >> text=long.txt");
  const prompts = await invoked(page, "send_prompt");
  assert.deepEqual(prompts.map(({ text, files }) => [text, files.length]), [["Read it", 1]]);
});

await test("the limits and the wrong types say what to do", async (page) => {
  await attach(page, { name: "tool.bin", mimeType: "", buffer: Buffer.from([1, 0, 2]) });
  await page.waitForSelector("#toast >> text=Crewdy cannot attach tool.bin.");
  await attach(page, { name: "film.mov", mimeType: "video/quicktime", buffer: Buffer.alloc(10 * 1024 * 1024 + 1) });
  await page.waitForSelector("#toast >> text=film.mov is larger than 10 MB");
  // The first bytes say PNG, and the rest is broken.
  await attach(page, { name: "broken.png", mimeType: "image/png", buffer: Buffer.concat([(await pictureBytes(page)).subarray(0, 24), Buffer.alloc(40)]) });
  await page.waitForSelector("#toast >> text=Crewdy cannot read the picture broken.png");
  assert.equal(await page.locator("#attachments > *").count(), 0);
  assert.deepEqual(await page.evaluate(() => mockDrafts()), []);
  await attach(page, ...Array.from({ length: 9 }, (_, n) => text(`note-${n}.txt`, "hi")));
  await page.waitForSelector("#toast >> text=Attach up to 8 files to one prompt");
  assert.equal(await page.locator(".chip").count(), 8);
});

await test("a removed file leaves the prompt and the core", async (page) => {
  await attach(page, await picture(page, "sofa.png"), text("a.txt", "one"));
  await loaded(page, ".attached-picture img", 1);
  await page.click('[aria-label="Remove sofa.png"]');
  await page.waitForFunction(() => mockDrafts().length === 0);
  assert.equal(await focused(page), "prompt");
  await page.click('[aria-label="Remove a.txt"]');
  assert.ok(await page.isHidden("#attachments"));
});

await test("each chat keeps its own files, and an error of the core gives them back", async (page) => {
  await attach(page, await picture(page, "sofa.png"));
  await loaded(page, ".attached-picture img", 1);
  await page.click("nav [data-bot=GROK]");
  await page.waitForSelector("#attachments", { state: "hidden" });
  await page.click("nav [data-bot=NOVA]");
  await loaded(page, ".attached-picture img", 1);
  await page.evaluate(() => { window.mockSendError = "The disk is full"; });
  await ask(page, "Look");
  await page.waitForSelector("#toast >> text=The disk is full");
  await loaded(page, ".attached-picture img", 1);
  assert.equal(await page.inputValue("#prompt"), "Look");
});

await test("a paste of a picture attaches it, and a paste of words stays words", async (page) => {
  const sofa = await picture(page, "image.png");
  assert.ok(await give(page, "#prompt", "paste", [sofa], { "text/html": "<img>" }));
  await loaded(page, ".attached-picture img", 1);
  // A copy from a document has its words and a picture of them.
  assert.ok(!await give(page, "#prompt", "paste", [sofa], { "text/plain": "Total 40" }));
  assert.ok(!await give(page, "#prompt", "paste", [], { "text/plain": "Hello" }));
  assert.equal(await page.locator(".attached-picture").count(), 1);
});

await test("a drop on the chat attaches a file, and a drop elsewhere does nothing", async (page) => {
  const sofa = await picture(page, "sofa.png");
  assert.ok(await give(page, "#messages", "dragover", [sofa]));
  assert.ok(await page.$eval("main.chat", (node) => node.classList.contains("dropping")));
  await shot(page, "files-drop");
  // The page takes it, or the window would open the file.
  assert.ok(await give(page, "#profile", "dragover", [sofa]));
  assert.ok(!await page.$eval("main.chat", (node) => node.classList.contains("dropping")));
  assert.ok(await give(page, "#profile", "drop", [sofa]));
  assert.ok(await give(page, "#messages", "drop", [sofa]));
  await loaded(page, ".attached-picture img", 1);
  assert.ok(!await page.$eval("main.chat", (node) => node.classList.contains("dropping")));
});

const work = async (page) => {
  await ask(page, "Make a small site for the sofa shop");
  await page.evaluate(() => mockMade("NOVA", "The site is ready. I made one page, its style, and two pictures.", [
    { path: "site/index.html", text: "<!doctype html>\n<h1>Sofa shop</h1>\n<script>alert(1)</script>\n", size: 5300 },
    { path: "site/style.css", text: "h1 { color: navy }", size: 1800 },
    { path: "site/hero.png", kind: "picture", data: mockPicture("#C05025"), size: 90_000 },
    { path: "site/logo.png", kind: "picture", data: mockPicture("#327871"), size: 30_000 },
    { path: "site/fonts.zip", kind: "other", size: 2_400_000 }]));
  await loaded(page, ".made .thumb img", 2);
};

for (const scheme of ["light", "dark"]) {
  await test(`the files of an answer show below it, in the ${scheme}`, at({ width: 1180, height: 720 }, scheme, async (page) => {
    await work(page);
    assert.deepEqual(await names(page, ".made .file-chip"), ["site/index.html", "site/style.css", "site/fonts.zip"]);
    assert.match(await page.textContent(".made"), /^Files.*2\.3 MB$/);
    await shot(page, `files-made-${scheme}`);
    await page.click('.made .thumb[title="hero.png"]');
    await loaded(page, "#file-view img", 1);
    await inside(page, "#file-view");
    await shot(page, `files-picture-${scheme}`);
    await page.keyboard.press("Escape");
    await page.click('.made .file-chip[title="site/index.html"]');
    await page.waitForSelector("#file-view pre");
    // The page of a bot shows as its text, and runs nothing.
    assert.match(await page.textContent("#file-view pre"), /<script>alert\(1\)<\/script>/);
    await shot(page, `files-text-${scheme}`);
  }));
}

await test("the preview shows the place of a file and saves a copy, and never opens the file", async (page) => {
  await work(page);
  await page.click('.made .file-chip[title="site/fonts.zip"]');
  await page.waitForSelector("#file-view >> text=Crewdy cannot show this kind of file.");
  assert.match(await page.textContent(".file-about"), /^site\/fonts\.zip · 2\.3 MB · /);
  await page.click("#file-view >> text=/Show in (Finder|folder)/");
  await page.click("#file-view >> text=Save a copy");
  await page.waitForSelector("#file-view >> text=Saved as /Users/me/Downloads/fonts.zip");
  assert.deepEqual([await invoked(page, "show_file"), await invoked(page, "save_file")], Array(2).fill([{ bot: "NOVA", path: "site/fonts.zip" }]));
  assert.equal((await invoked(page, "open_url")).length + (await invoked(page, "open_link")).length, 0);
  await page.evaluate(() => mockGone("NOVA", "site/fonts.zip"));
  await page.click("#file-view >> text=Save a copy");
  await page.waitForSelector("#file-view >> text=is not in the folder of this bot any more");
});

await test("the details list the newest files of a bot", async (page) => {
  const group = '#profile [data-group="files"]';
  await page.waitForSelector(`${group} >> text=None yet`);
  await work(page);
  await page.waitForSelector(`${group} >> text=5 files`);
  await page.click(`${group} summary`);
  assert.equal(await page.locator(`${group} .line-button`).count(), 5);
  await page.click(`${group} >> text=style.css`);
  await page.waitForSelector("#file-view pre >> text=color: navy");
  await page.click("#file-view .default");
  await page.$eval(group, (node) => node.scrollIntoView({ block: "nearest" }));
  await shot(page, "files-details");
});

await test("an answer with many files leads to all files of the bot", async (page) => {
  await page.click(".topbar #details-toggle");
  await ask(page, "Make many");
  await page.evaluate(() => mockMade("NOVA", "Done", Array.from({ length: 12 }, (_, n) => ({ path: `n${n}.md`, text: "x" }))));
  await page.click(".made >> text=All files");
  await page.waitForSelector('#profile [data-group="files"][open] >> text=n11.md');
});

await test("a picture that is gone keeps its place, and its preview says so", async (page) => {
  await ask(page, "Draw");
  await page.evaluate(() => { mockMade("NOVA", "Here", [{ path: "a.png", kind: "picture", data: mockPicture() }]); mockGone("NOVA", "a.png"); });
  await page.waitForSelector(".thumb.gone");
  await page.click(".thumb.gone");
  await page.waitForSelector("#file-view >> text=a.png is not in the folder of this bot any more");
});

const choice = (page, label) => page.locator(`#profile .models select[aria-label="${label}"]`);
const options = (page, label) => choice(page, label).locator("option").allTextContents();

await test("a bot can have its own model and effort", async (page) => {
  await page.waitForFunction(() => document.querySelector(".models select:not(:disabled)"));
  assert.deepEqual(await options(page, "Model"), ["Claude Code default", "Opus", "Haiku"]);
  assert.deepEqual(await options(page, "Effort"), ["Claude Code default", "Low", "Medium", "High", "Extra high", "Max"]);
  await choice(page, "Model").selectOption("opus");
  await page.waitForFunction(() => calls.some(([cmd]) => cmd === "set_model"));
  await choice(page, "Effort").selectOption("high");
  await page.waitForFunction(() => calls.filter(([cmd]) => cmd === "set_model").length === 2);
  await page.$eval("#profile .models", (node) => node.scrollIntoView({ block: "nearest" }));
  await shot(page, "files-model");
  // This model has no levels, so the old level goes.
  await choice(page, "Model").selectOption("haiku");
  await page.waitForSelector(".models >> text=Not for this model");
  assert.deepEqual((await invoked(page, "set_model")).map(({ model, effort }) => [model, effort]), [["opus", ""], ["opus", "high"], ["haiku", ""]]);
  assert.equal((await invoked(page, "list_models")).length, 1);
});

await test("a model that is gone says so, and Check again asks the agent", async (page) => {
  await page.waitForFunction(() => document.querySelector(".models select:not(:disabled)"));
  await page.evaluate(() => { Object.assign(mockState().bots[0], { model: "old-model", effort: "high" }); mockEmit("changed"); });
  await page.waitForSelector('.models option:checked >> text=old-model (not offered now)', { state: "attached" });
  assert.equal(await choice(page, "Effort").evaluate((node) => node.selectedOptions[0].textContent), "high (not offered now)");
  await page.evaluate(() => mockModels({ claude: [{ id: "old-model", name: "Old", efforts: ["high"], is_default: true }] }));
  await page.click("[data-key=agent-change]");
  await page.click("#profile .agents .link-button");
  await page.waitForSelector('.models option:checked >> text="Old"', { state: "attached" });
  assert.deepEqual(await options(page, "Effort"), ["Claude Code default", "High"]);
});

await test("an agent that gives no list says why", async (page) => {
  await page.evaluate(() => { mockModels({ claude: null }); });
  await page.click("[data-key=agent-change]");
  await page.click("#profile .agents .link-button");
  await page.waitForSelector("#profile >> text=Crewdy could not read the models of Claude Code. The agent did not answer");
  assert.equal(await page.locator(".models").count(), 0);
  await tab(page, "Memories");
  await tab(page, "Profile");
  assert.equal((await invoked(page, "list_models")).length, 2);
});

await test("the smallest window keeps the files inside the chat", at({ width: 820, height: 520 }, "light", async (page) => {
  await work(page);
  await attach(page, await picture(page, "sofa.png"), await picture(page, "a-very-long-name-for-a-picture-of-a-sofa.png"), text("notes.md", "hi"));
  await loaded(page, ".attached-picture img", 2);
  await inside(page, "#composer");
  assert.ok(await page.$eval(".messages", (node) => node.scrollWidth <= node.clientWidth), "the chat scrolls to the side");
  await shot(page, "files-small");
  await page.click('.made .thumb[title="hero.png"]');
  await loaded(page, "#file-view img", 1);
  await inside(page, "#file-view");
  await shot(page, "files-small-view");
}));
