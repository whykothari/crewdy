// Import a bot, share a chat, and report a problem, with a fake bridge.
import assert from "node:assert/strict";
import { focused, inside, invoked, mod, openPane, shot, test } from "./page-kit.mjs";

const sheet = (page, id) => page.waitForSelector(`#${id}[open]`);
const heading = (page, id) => page.textContent(`#${id} h2`);
const press = (page, id, label) => page.click(`#${id} .flow-acts >> text="${label}"`);
const failure = (page, id) => page.waitForSelector(`#${id} .field-error:not([hidden])`).then((node) => node.textContent());

async function startImport(page, source = "Gemini", text = "Gem: Trip planner") {
  await page.click("#side-add");
  await page.click("#bot-menu >> text=Import a bot…");
  await sheet(page, "import");
  if (source) await page.click(`.import-sources label:has-text("${source}")`);
  if (text) await page.fill("#import textarea", text);
}

async function checkImport(page) {
  await startImport(page);
  await press(page, "import", "Read with Claude Code");
  await page.waitForSelector(".import-bot");
}

await test("import has the steps of each app, and says who reads the text", async (page) => {
  await startImport(page, null, null);
  assert.deepEqual(await page.$$eval(".import-sources span", (n) => n.map((x) => x.textContent)), ["Claude", "Codex", "Gemini", "Grok Bot", "Other app"]);
  assert.match(await page.textContent(".import-steps"), /Export data/);
  assert.match(await page.textContent("#import .flow-body"), /Crewdy reads project files by itself, on this computer/);
  assert.match(await page.textContent("#import .flow-body"), /Text from someone else can hold instructions/);
  await shot(page, "import-source");
  // The arrows move through the apps, as in any radio group.
  await page.keyboard.press("ArrowRight");
  assert.match(await page.textContent(".import-steps"), /AGENTS\.md/);
  assert.match(await focused(page), /from-codex/);
  await page.click(".import-sources label:has-text('Gemini')");
  assert.match(await page.textContent("#import .flow-body"), /Claude Code reads this text to find the bots, which uses a little of your plan/);
  await press(page, "import", "Read with Claude Code");
  assert.equal(await failure(page, "import"), "Pick a file or paste a text first");
  assert.deepEqual(await invoked(page, "preview_import"), []);
});

await test("an agent that is not ready shows what to do", async (page) => {
  await startImport(page);
  await page.selectOption("#import .import-agent select", "codex");
  assert.match(await page.textContent("#import .problem"), /Run codex login/);
  await page.waitForSelector("#import .flow-acts >> text=Read with Codex");
});

await test("Crewdy asks before an agent reads a text that Crewdy cannot read itself", async (page) => {
  await startImport(page, "Claude", "My project says: be kind");
  await press(page, "import", "Find the bots");
  await page.waitForSelector("#import .banner >> text=Crewdy cannot read this text by itself");
  assert.deepEqual((await invoked(page, "preview_import")).map(({ harness }) => harness), [""]);
  await shot(page, "import-asks");
  // A new text gets a new try with no agent.
  await page.type("#import textarea", "!");
  assert.equal(await page.locator("#import .banner").count(), 0);
  assert.equal(await page.inputValue("#import textarea"), "My project says: be kind!");
  await press(page, "import", "Find the bots");
  await press(page, "import", "Read with Claude Code");
  await page.waitForSelector(".import-bot");
  assert.equal((await invoked(page, "preview_import")).at(-1).harness, "claude");
});

await test("the files of a new Claude export go in as one list", async (page) => {
  await startImport(page, null, null);
  const file = (name, prompt) => ({ name: `${name}.json`, mimeType: "application/json", buffer: Buffer.from(JSON.stringify({ name, prompt_template: prompt })) });
  await page.setInputFiles("#import input[type=file]", [file("Trips", "Ask first"), file("Mail", "Sort it")]);
  await page.locator(".import-file .label").nth(1).waitFor();
  assert.deepEqual(await page.$$eval(".import-file .label", (n) => n.map((x) => x.textContent)), ["Trips.json", "Mail.json"]);
  await shot(page, "import-files");
  await press(page, "import", "Find the bots");
  await page.waitForSelector(".import-bot");
  const [{ text, harness }] = await invoked(page, "preview_import");
  assert.deepEqual([JSON.parse(text).map(({ name }) => name), harness], [["Trips", "Mail"], ""]);
});

await test("a zip file is refused before Crewdy reads it", async (page) => {
  await startImport(page, null, null);
  await page.setInputFiles("#import input[type=file]", { name: "data.zip", mimeType: "application/zip", buffer: Buffer.from([80, 75, 0, 1]) });
  assert.match(await failure(page, "import"), /data\.zip is not a text file\. Unzip it first/);
});

await test("the person checks, changes, and unticks what comes in", async (page) => {
  await checkImport(page);
  assert.equal(await heading(page, "import"), "Check these 2 bots");
  assert.equal(await focused(page), "import-title");
  assert.match(await page.textContent(".import-bot .problem"), /hears only English letters/);
  assert.match(await page.textContent(".import-fields"), /They come in turned off/);
  assert.match(await page.textContent(".import-fields"), /could not read the time/);
  assert.match(await page.textContent(".import-apps"), /Gmail, Calendar.*connect each app again/);
  await shot(page, "import-check");
  await page.fill('.import-bot [data-key="name"]', "Voyager");
  assert.equal(await page.textContent(".import-toggle .item-name"), "Voyager");
  await page.uncheck("[aria-label='Import fact 1']");
  await page.fill("[aria-label='Fact 2']", "I like aisle seats");
  await page.uncheck("[aria-label='Import routine 2']");
  await page.selectOption("[aria-label='How often']", "day-1");
  await page.fill("[aria-label='Time']", "07:15");
  assert.equal(await page.locator(".import-routine .problem").count(), 0);
  await page.uncheck("[aria-label='Import Inbox helper']");
  assert.match(await page.textContent(".import-bot.is-out"), /Stays out/);
  await page.locator(".import-routine").first().scrollIntoViewIfNeeded();
  await shot(page, "import-changed");
  await press(page, "import", "Add 1 bot");
  await page.waitForSelector(".import-made");
  assert.deepEqual((await invoked(page, "apply_import"))[0], { from: "gemini", harness: "claude", bots: [{ name: "Voyager", role: "Plans trips", instructions: "Ask for the dates first.\nThen show three plans.",
    apps: ["Gmail", "Calendar"], memories: ["I like aisle seats"], routines: [{ name: "Fares", instruction: "Look for cheaper flights", schedule: "15 7 * * mon" }] }] });
});

await test("the last step has a link to each new bot", async (page) => {
  await checkImport(page);
  await press(page, "import", "Add 2 bots");
  await page.waitForSelector(".import-made");
  assert.equal(await heading(page, "import"), "2 bots are in the crew");
  assert.match(await page.textContent(".import-next"), /The routines are off.*Connect these apps again: Gmail, Calendar/);
  await shot(page, "import-done");
  await page.click("[aria-label='Teach the name Trip planner']");
  await sheet(page, "teach");
  await page.click("#teach-cancel");
  await page.click("[aria-label='Open the chat with Inbox helper']");
  await page.waitForFunction(() => document.getElementById("title").textContent === "Inbox helper");
  assert.equal(await page.locator("#import[open]").count(), 0);
});

await test("a name that Crewdy cannot use stops the import at its box", async (page) => {
  await checkImport(page);
  await page.click(".import-bot:nth-of-type(2) .import-toggle");
  const names = page.locator('.import-bot [data-key="name"]');
  for (const [name, why] of [["R2", /2 to 20 English letters/], ["Nova", /Another bot has the name Nova/], ["trip planner", /Another bot has the name trip planner/]]) {
    await names.nth(1).fill(name);
    await press(page, "import", "Add 2 bots");
    assert.match(await failure(page, "import"), why);
    assert.equal(await page.evaluate(() => document.activeElement.value), name);
  }
  assert.deepEqual(await invoked(page, "apply_import"), []);
  await names.nth(1).fill("Mail");
  await page.fill("[aria-label='Fact 1']", "x".repeat(301));
  await press(page, "import", "Add 2 bots");
  assert.match(await failure(page, "import"), /Fact 1 of Trip planner is too long/);
  await page.fill("[aria-label='Fact 1']", "Short");
  await page.evaluate(() => { window.mockImportError = "Crewdy could not save"; });
  await press(page, "import", "Add 2 bots");
  await page.waitForSelector("#import .field-error >> text=Crewdy could not save");
  assert.equal(await names.nth(1).inputValue(), "Mail");
});

await test("Escape asks before it drops a checked import, and stops the wait for an agent", async (page) => {
  await page.evaluate(() => { window.mockReadMs = 1000; });
  await startImport(page);
  await press(page, "import", "Read with Claude Code");
  await page.waitForSelector("#import .flow-acts >> text=Claude Code reads the text");
  await shot(page, "import-reads");
  await page.keyboard.press("Escape");
  assert.equal(await page.locator("#import[open]").count(), 0);
  // The late answer opens nothing.
  await page.waitForTimeout(1200);
  await startImport(page);
  assert.equal(await heading(page, "import"), "Import a bot");
  await press(page, "import", "Read with Claude Code");
  await page.waitForSelector(".import-bot");
  await page.keyboard.press("Escape");
  await sheet(page, "confirm");
  // The browser tells the page a moment later that the question closed.
  await page.evaluate(() => document.getElementById("confirm").addEventListener("close", () => { window.confirmClosed = true; }, { once: true }));
  await page.click("#confirm >> text=Cancel");
  assert.equal(await page.locator(".import-bot").count(), 2);
  await page.waitForFunction(() => window.confirmClosed);
  await page.keyboard.press("Escape");
  await page.click("#confirm-ok");
  await page.waitForFunction(() => !document.getElementById("import").open);
});

await test("the welcome page and the palette open the import", async (page) => {
  await page.keyboard.press(`${mod}+k`);
  await page.fill("#palette-input", "import");
  await page.keyboard.press("Enter");
  await sheet(page, "import");
  await page.keyboard.press("Escape");
  await page.evaluate(() => { mockState().bots = []; mockState().page = ""; mockEmit("changed"); });
  await page.click(".welcome >> text=Import a bot from another app");
  await sheet(page, "import");
});

const TOOLS = { name: "Shell", input: "ls /Users/samlee/trips", output: "plan.md", status: "done", who: "you" };
async function startShare(page) {
  await page.evaluate((call) => {
    mockState().history.NOVA = [];
    mockReply("NOVA", "Hello! What do you need?", [], { prompt: "Hi", origin: "user" });
    mockReply("NOVA", "I wrote to sam@example.com. The key is ••••••.", [], { prompt: "Mail Sam at sam@example.com, or call 416-555-0199", origin: "user", calls: [call] });
    mockReply("NOVA", "<b>Done</b>\n\nAll plans are ready.", [], { prompt: "Thanks", origin: "user" });
    window.mockDetails = [["email", "sam@example.com", "[email]"], ["phone", "416-555-0199", "[phone]"], ["folder", "/Users/samlee", "~"]];
  }, TOOLS);
  await page.waitForFunction(() => /All plans/.test(document.getElementById("messages").textContent));
  await page.click("#share");
  await sheet(page, "share-chat");
}
const file = (page) => page.textContent(".share-file");

await test("Share shows the exact file, with the private details taken out", async (page) => {
  await startShare(page);
  assert.equal(await heading(page, "share-chat"), "Share the chat with Nova");
  assert.match(await page.textContent(".share-options"), /It uploads nothing/);
  assert.match(await file(page), /Mail Sam at \[email\], or call \[phone\]/);
  assert.match(await file(page), /<b>Done<\/b>/);
  assert.doesNotMatch(await file(page), /sam@example|samlee|Shell/);
  assert.match(await page.textContent(".share-options"), /1 key or password taken out already/);
  assert.deepEqual(await page.$$eval(".share-gone", (n) => n.map((x) => x.textContent)), ["sam@example.com", "416-555-0199"]);
  await shot(page, "share");
  // A detail of a tool shows only when the tools go in, and it starts taken out.
  await page.click("[data-key='share-tools']");
  assert.match(await file(page), /Shell: ls ~\/trips/);
  assert.equal(await page.locator(".share-gone").count(), 3);
  await page.uncheck("[aria-label='Take out sam@example.com']");
  await page.waitForFunction(() => document.querySelector(".share-file").textContent.includes("Mail Sam at sam@example.com, or call [phone]"));
  assert.match(await page.textContent(".share-details"), /stays in the file/);
  await shot(page, "share-tools");
  await press(page, "share-chat", "Save file");
  await page.waitForSelector(".share-path");
  const [{ chat, turns, tools, hide }] = await invoked(page, "share_chat");
  assert.deepEqual([chat, turns.length, tools, hide], ["NOVA", 3, true, ["416-555-0199", "/Users/samlee"]]);
  assert.match(await page.textContent("#share-chat"), /The file is ready.*It is on this computer only.*Crewdy Nova chat\.html/);
  await shot(page, "share-saved");
  await press(page, "share-chat", "Copy path");
  await page.waitForFunction(() => document.getElementById("toast").textContent === "Path copied");
});

await test("two fast choices show what the file gets, also when the first answer comes last or fails", async (page) => {
  await startShare(page);
  await page.evaluate(() => { window.mockPreviewWaits = [150]; });
  const row = (text) => `[aria-label='Take out ${text}']`;
  await page.uncheck(row("sam@example.com"));
  await page.uncheck(row("416-555-0199"));
  await page.waitForTimeout(250);
  assert.match(await file(page), /sam@example\.com.*416-555-0199/s);
  await page.evaluate(() => { window.mockPreviewError = "Crewdy could not read the chat"; });
  await page.click(row("sam@example.com"));
  await page.waitForSelector("#share-chat >> text=could not read the chat");
  assert.equal(await page.isChecked(row("sam@example.com")), false, "the choice goes back to what the preview shows");
});

await test("the person leaves messages out, or starts at one", async (page) => {
  await startShare(page);
  await page.uncheck(".share-turn:nth-of-type(2) > input");
  assert.doesNotMatch(await file(page), /I wrote to/);
  assert.match(await page.textContent(".share-all"), /2 of 3 messages/);
  assert.ok(await page.$eval("[data-key='share-all']", (node) => node.indeterminate));
  assert.equal(await page.locator(".share-details").count(), 0);
  await shot(page, "share-picked");
  await page.focus("[aria-label='Start at message 3']");
  await page.keyboard.press("Enter");
  assert.match(await page.textContent(".share-all"), /1 of 3 messages/);
  await page.click("[data-key='share-all']");
  assert.match(await page.textContent(".share-all"), /All 3 messages/);
  await page.uncheck("[data-key='share-all']");
  assert.ok(await page.isDisabled("#share-chat .push.default"));
  await page.check(".share-turn:nth-of-type(1) > input");
  await page.evaluate(() => { window.mockShareError = "The disk is full"; });
  await press(page, "share-chat", "Save file");
  assert.equal(await failure(page, "share-chat"), "The disk is full");
  await page.keyboard.press("Escape");
  assert.equal(await page.locator("#share-chat[open]").count(), 0);
});

await test("a chat of 2,000 messages opens for sharing in a moment", async (page) => {
  await page.evaluate(() => {
    mockState().history.NOVA = Array.from({ length: 2000 }, (_, at) => ({ time: 1762880400 + at, prompt: `Question ${at}`, answer: `Answer ${at}. `.repeat(12), answered: 1762880400 + at }));
    mockEmit("changed");
  });
  await page.waitForFunction(() => /Answer 1999/.test(document.getElementById("messages").textContent));
  await page.click("#share");
  await page.waitForSelector(".share-turn");
  const took = await page.evaluate(() => { const start = performance.now(); document.querySelector(".share-turn > input").click(); document.querySelector(".share-file").getBoundingClientRect(); return performance.now() - start; });
  assert.ok(took < 500, `a tick took ${Math.round(took)} ms`);
});

async function startReport(page) {
  await page.click("#corner");
  await page.hover("#support-item");
  await page.click("#support-menu >> text=Report a problem…");
  await sheet(page, "report");
}

await test("a report shows every line, and opens GitHub only after the person says so", async (page) => {
  await startReport(page);
  assert.equal(await focused(page), "report-steps");
  assert.match(await page.textContent("#report"), /It adds no chat, no memory, and no file/);
  await press(page, "report", "See the report");
  assert.equal(await failure(page, "report"), "Write what went wrong first");
  await page.fill("#report textarea", "The bot went on after Stop");
  await shot(page, "report-write");
  await press(page, "report", "See the report");
  await page.waitForSelector(".report-body");
  assert.match(await page.textContent("#report .banner"), /This is public.*GitHub gets this text when its page opens/);
  assert.match(await page.inputValue(".report-body"), /The bot went on after Stop[^]*Crewdy 0\.2\.0/);
  await shot(page, "report-check");
  await page.fill("[data-key='report-title']", "");
  await press(page, "report", "Open GitHub");
  assert.equal(await failure(page, "report"), "Write a title first");
  await page.fill("[data-key='report-title']", "Stop does not stop");
  await page.fill(".report-body", "Only this line");
  assert.equal(await page.locator("#report[open]").count(), 1);
  await press(page, "report", "Open GitHub");
  await page.waitForFunction(() => /open in your browser/.test(document.getElementById("toast").textContent));
  assert.deepEqual((await invoked(page, "send_report")).at(-1), { report: { title: "Stop does not stop", body: "Only this line" } });
  assert.equal(await page.locator("#report[open]").count(), 0);
});

await test("Back and Escape keep what the person wrote", async (page) => {
  await startReport(page);
  await page.fill("#report textarea", "It is slow");
  await press(page, "report", "See the report");
  await page.waitForSelector(".report-body");
  await press(page, "report", "Back");
  assert.equal(await page.inputValue("#report textarea"), "It is slow");
  await page.keyboard.press("Escape");
  await startReport(page);
  assert.equal(await page.inputValue("#report textarea"), "It is slow");
  assert.deepEqual(await invoked(page, "send_report"), []);
});

await test("after a crash one quiet line asks, and Not now forgets it", async (page) => {
  await page.evaluate(() => mockCrash("panicked at crates/core/src/a.rs:12:5"));
  await page.waitForSelector("#crash");
  assert.match(await page.textContent("#crash"), /Crewdy stopped with an error the last time.*Nothing was sent/);
  await shot(page, "crash");
  await page.click("#crash >> text=Report…");
  await page.waitForSelector("#report .banner >> text=The report has that error");
  // The error is enough, so the person can leave the box empty.
  await press(page, "report", "See the report");
  await page.waitForSelector(".report-body");
  assert.match(await page.inputValue(".report-body"), /panicked at crates\/core/);
  await press(page, "report", "Cancel");
  await page.click("#crash >> text=Not now");
  await page.waitForFunction(() => document.getElementById("crash").hidden);
  assert.equal((await invoked(page, "forget_crash")).length, 1);
});

await test("Privacy turns off the question after an error", async (page) => {
  await openPane(page, "Privacy");
  await page.click("#settings .setting:has-text('Ask to report an error')");
  await page.waitForFunction(() => mockSettings().bug_reports === false);
});

for (const [name, size, scheme] of [["dark", { width: 1180, height: 720 }, "dark"], ["small", { width: 760, height: 560 }, "light"]]) {
  const body = async (page) => {
    await page.evaluate(() => mockCrash("panicked at crates/core/src/a.rs:12:5"));
    await page.waitForSelector("#crash");
    await shot(page, `share-${name}-crash`);
    const fits = async (id) => {
      await inside(page, `#${id} .flow-foot`);
      assert.ok(await page.$eval(`#${id} .flow-body`, (node) => node.scrollWidth <= node.clientWidth), `${id} scrolls sideways`);
    };
    await startImport(page, null, null);
    await fits("import");
    await shot(page, `share-${name}-import-source`);
    await page.keyboard.press("Escape");
    await checkImport(page);
    await fits("import");
    await shot(page, `share-${name}-import-check`);
    await press(page, "import", "Add 2 bots");
    await page.waitForSelector(".import-made");
    await shot(page, `share-${name}-import-done`);
    await press(page, "import", "Done");
    await page.click("nav button:has-text('Nova')");
    await startShare(page);
    await fits("share-chat");
    await shot(page, `share-${name}-share`);
    await page.keyboard.press("Escape");
    await startReport(page);
    await press(page, "report", "See the report");
    await page.waitForSelector(".report-body");
    await fits("report");
    await shot(page, `share-${name}-report`);
  };
  await test(`the sheets fit and read well: ${name}`, Object.assign(body, { size, scheme }));
}
