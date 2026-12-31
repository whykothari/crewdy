// Import a bot, share a chat, and report a problem, with the real core. In test mode a file goes to the temp data folder,
// and a page that Crewdy opens only goes to the server log.
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import assert from "node:assert/strict";
import { browser, call, mod, open, openCrew, say, shot, test, until } from "./server-kit.mjs";

const press = (page, id, label) => page.click(`#${id} .flow-acts >> text="${label}"`);
const opened = (server) => server.log.filter((line) => line.startsWith("open: ")).map((line) => new URL(line.slice(6)));
const key = `ghp_${"a1B2".repeat(9)}`;

await test("a Claude export becomes a bot, with no agent and no key", async ({ page, server }) => {
  await open(page, server);
  await page.click("text=Import a bot from another app");
  const project = { uuid: "1", name: "Trip-planner (2)", description: "Plans trips", prompt_template: `Ask for the dates first. My key is ${key}`, docs: [] };
  await page.setInputFiles("#import input[type=file]", { name: "trips.json", mimeType: "application/json", buffer: Buffer.from(JSON.stringify(project)) });
  await press(page, "import", "Find the bots");
  await page.waitForSelector(".import-bot");
  assert.equal(await page.inputValue('.import-bot [data-key="name"]'), "Trip planner");
  assert.match(await page.textContent(".import-fields .problem"), /Trip-planner \(2\)/);
  assert.doesNotMatch(await page.inputValue(".import-fields textarea"), /ghp_/);
  assert.equal((await call(server, "view")).bots.length, 0);
  await shot(page, "import-check");
  await page.fill('.import-bot [data-key="name"]', "Voyager");
  await press(page, "import", "Add 1 bot");
  await page.click("[aria-label='Open the chat with Voyager']");
  await page.waitForFunction(() => document.getElementById("title").textContent === "Voyager");
  await page.waitForSelector(".note-line >> text=Imported from Claude");
  const [{ id }] = (await call(server, "view")).bots;
  const { role, instructions } = await call(server, "bot_profile", { bot: id });
  assert.deepEqual([role, instructions], ["Plans trips", "Ask for the dates first. My key is ••••••"]);
});

await test("the core reads nothing with an agent before the person says so", async ({ page, server }) => {
  await open(page, server);
  await page.click("text=Import a bot from another app");
  await page.fill("#import textarea", "My project says: be kind");
  await press(page, "import", "Find the bots");
  await page.waitForSelector("#import .banner >> text=Crewdy cannot read this text by itself");
  await page.selectOption("#import .import-agent select", { label: "Test agent" });
  await press(page, "import", "Read with Test agent");
  // The test agent gives no list of bots.
  await page.waitForSelector("#import .field-error >> text=Crewdy found no assistant in this text");
});

await test("the facts and the routines come in as the person left them, and the routines are off", async ({ server }) => {
  const bot = { name: "Nova", role: "", instructions: "Help", memories: ["I eat no nuts"], routines: [{ name: "Meals", instruction: "Plan my meals", schedule: "0 9 * * mon" }], apps: ["Gmail"] };
  const [id] = await call(server, "apply_import", { from: "other", bots: [bot], harness: "stub" });
  const [routine] = await call(server, "list_routines", { bot: id });
  assert.deepEqual([routine.name, routine.on, routine.schedule], ["Meals", false, "0 9 * * mon"]);
  assert.deepEqual((await call(server, "list_memories", { bot: id })).map((fact) => fact.text), ["I eat no nuts"]);
  // A fact that is too long stops the import before the first bot.
  await assert.rejects(call(server, "apply_import", { from: "other", bots: [{ ...bot, name: "Ada", memories: ["x".repeat(301)] }], harness: "stub" }));
  assert.equal((await call(server, "view")).bots.length, 1);
});

await test("a shared chat is one file that shows what the person saw, and runs nothing", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  await say(server, nova, "This stays out");
  await say(server, nova, "Mail sam@example.com or call 416-555-0199 <script>document.title = 'ran'</script><img src=x onerror=\"document.title='ran'\">");
  await say(server, nova, "Thanks, write to lee@example.com");
  await page.waitForFunction(() => /Thanks/.test(document.getElementById("messages").textContent));
  await page.click("#share");
  await page.waitForSelector("#share-chat[open]");
  await page.uncheck(".share-turn:nth-of-type(1) > input");
  await page.uncheck("[aria-label='Take out lee@example.com']");
  await shot(page, "share");
  const shown = await page.$$eval(".share-turn:not(.is-out) .share-words", (nodes) => nodes.map((node) => node.textContent));
  await press(page, "share-chat", "Save file");
  const place = await page.textContent(".share-path");
  assert.equal(path.dirname(place), path.join(server.data, "exports"));
  assert.deepEqual(readdirSync(path.join(server.data, "exports")), ["Crewdy Nova chat.html"]);
  const text = readFileSync(place, "utf8");
  assert.ok(!/<script|<img|sam@example|555-0199|This stays out/.test(text) && text.includes("lee@example.com") && text.includes("[email]") && text.includes("[phone]"));

  const context = await browser.newContext();
  const file = await context.newPage();
  const asked = [];
  file.on("request", (request) => asked.push(request.url()));
  await file.goto(pathToFileURL(place).href);
  assert.equal(await file.title(), "Nova");
  assert.equal(await file.locator("script, img, iframe, link, form").count(), 0);
  assert.equal(asked.length, 1, `the file loads ${asked.join(" ")}`);
  assert.deepEqual(await file.$$eval("section p", (nodes) => nodes.map((node) => node.textContent)), shown);
  await shot(file, "shared-file");
  await context.close();
});

await test("the sheet and the file have the same words when a detail is a part of a longer word", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  const home = homedir();
  await say(server, nova, `Look in ${home}/notes and in ${home}uel/notes`);
  await say(server, nova, "Write to sam@example.com and to asam@example.com");
  await page.waitForFunction(() => /asam@/.test(document.getElementById("messages").textContent));
  const both = async (keep) => {
    await page.click("#share");
    await page.waitForSelector("#share-chat[open]");
    for (const text of keep) {
      await page.uncheck(`[aria-label='Take out ${text}']`);
      await page.waitForFunction((kept) => document.querySelector(".share-file").textContent.includes(` ${kept}`), text);
    }
    const shown = await page.$$eval(".share-author, .share-words", (nodes) => nodes.map((node) => node.textContent));
    await press(page, "share-chat", "Save file");
    const html = readFileSync(await page.textContent(".share-path"), "utf8");
    await press(page, "share-chat", "Done");
    const written = await page.evaluate((text) => [...new DOMParser().parseFromString(text, "text/html").querySelectorAll("h2, section p")].map((node) => node.textContent), html);
    assert.deepEqual(written, shown);
    return shown.join("\n");
  };
  assert.ok((await both([])).includes(`Look in ~/notes and in ${home}uel/notes`));
  assert.match(await both(["sam@example.com"]), /Write to sam@example\.com and to \[email\]/);
});

await test("tool details go in the file only with the switch", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  await call(server, "send_prompt", { bot: nova, text: "run ls /tmp/plans" });
  const { approvals: [approval] } = await until(() => call(server, "view"), (view) => view.approvals.length === 1);
  await call(server, "decide_approval", { id: approval.id, decision: "once" });
  await page.waitForSelector(".reply >> text=Done");
  const save = async (withTools) => {
    await page.click("#share");
    await page.waitForSelector("#share-chat[open]");
    assert.equal(await page.isChecked("[data-key='share-tools']"), false);
    if (withTools) await page.click("[data-key='share-tools']");
    assert.equal(await page.locator(".share-file pre").count(), withTools ? 1 : 0);
    await press(page, "share-chat", "Save file");
    const text = readFileSync(await page.textContent(".share-path"), "utf8");
    await press(page, "share-chat", "Done");
    return text;
  };
  assert.ok(!(await save(false)).includes("<pre>"));
  assert.match(await save(true), /<pre>Shell: ls \/tmp\/plans/);
});

await test("a report opens a filled GitHub page only after the last step", async ({ page, server }) => {
  await openCrew(page, server, "Nova");
  await page.keyboard.press(`${mod}+k`);
  await page.fill("#palette-input", "report");
  await page.keyboard.press("Enter");
  await page.fill("#report textarea", "Stop does nothing");
  await press(page, "report", "See the report");
  await page.waitForSelector(".report-body");
  const body = await page.inputValue(".report-body");
  assert.match(body, /Stop does nothing[^]*### Versions[^]*- Crewdy \d/);
  await shot(page, "report");
  assert.deepEqual(opened(server), []);
  await page.fill(".report-body", `${body}\nMail me at sam@example.com, key ${key}`);
  await press(page, "report", "Open GitHub");
  const [url] = await until(() => opened(server), (list) => list.length === 1);
  assert.equal(url.origin + url.pathname, "https://github.com/whykothari/crewdy/issues/new");
  assert.equal(url.searchParams.get("title"), "Stop does nothing");
  assert.equal(url.searchParams.get("body"), `${body}\nMail me at [email], key ••••••`);
});

await test("a crash asks once, shows no chat text, and goes away with Not now", async ({ page, server }) => {
  await openCrew(page, server, "Nova");
  mkdirSync(server.data, { recursive: true });
  const crash = () => writeFileSync(path.join(server.data, "crash.txt"), "panicked at crates/core/src/a.rs:12:5:\nbad index");
  crash();
  await page.click("#crash >> text=Report…");
  await press(page, "report", "See the report");
  await page.waitForSelector(".report-body");
  assert.match(await page.inputValue(".report-body"), /### Error[^]*crates\/core\/src\/a\.rs:12:5/);
  await page.keyboard.press("Escape");
  assert.ok(await page.isVisible("#crash"));
  await page.click("#crash >> text=Not now");
  await page.waitForFunction(() => document.getElementById("crash").hidden);
  assert.ok(!readdirSync(server.data).includes("crash.txt"));
  assert.deepEqual(opened(server), []);
  // The person can turn the question off.
  const settings = await call(server, "settings");
  await call(server, "set_settings", { settings: { ...settings, bug_reports: false } });
  crash();
  assert.equal((await call(server, "view")).crashed, false);
});
