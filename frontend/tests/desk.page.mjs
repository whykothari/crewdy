// The quick chat, the island, and the Desktop settings, with the fake bridge.
import assert from "node:assert/strict";
import { test, shot, invoked, openPane, title, ask, mod } from "./page-kit.mjs";

const quick = (body) => Object.assign(body, { size: { width: 400, height: 580 }, address: "index.html?quick", ready: "#title .avatar" });
const island = (body) => Object.assign(body, { size: { width: 460, height: 440 }, address: "island.html", ready: "#island" });
const approval = { id: "a1", chat: "GROK", bot: "GROK", exchange: 1, tool: "Shell", title: "Run a command", detail: "cargo test --workspace", sensitive: null, rule: null, warnings: [], created: 1, expires: 4e9 };
const change = (page, body, ...args) => page.evaluate(body, ...args).then(() => page.evaluate(() => mockEmit("changed")));
const lastShape = async (page) => (await invoked(page, "island_shape")).at(-1);

await test("the quick chat has one chat, and its name opens the list of bots", quick(async (page) => {
  for (const part of [".topbar", ".sidebar", ".details", "#share", "#chat-menu"]) assert.equal(await page.isVisible(part), false, part);
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 400);
  await shot(page, "quick");
  await page.click("#title");
  assert.deepEqual(await page.$$eval("#palette-list .label", (nodes) => nodes.map((node) => node.textContent)), ["Nova", "Grok"]);
  await shot(page, "quick-list");
  await page.click("#palette-list >> text=Grok");
  await page.waitForFunction(() => document.getElementById("title").textContent === "Grok");
  await ask(page, "Hello");
  await page.waitForSelector(".bubble.you >> text=Hello");
  await page.click("#open-in-crewdy");
  assert.deepEqual(await invoked(page, "show_app"), [{ page: "GROK" }]);
}));

await test("a picked part of the screen goes with the next prompt", quick(async (page) => {
  await page.click("#plus");
  await page.click("#pick-screen");
  await page.waitForSelector(".attached-picture img");
  await page.click(".chip-remove");
  assert.ok(await page.isHidden("#attachments"));
  await change(page, () => { mockState().picture = true; });
  await page.waitForSelector(".attached-picture img");
  await shot(page, "quick-picture");
  await ask(page, "What is this?");
  await page.waitForSelector(".message.you img");
  assert.equal((await invoked(page, "send_prompt")).at(-1).files.length, 1);
}));

await test("Escape closes what is open first, then the quick chat", quick(async (page) => {
  await page.keyboard.press(`${mod}+KeyK`);
  await page.waitForSelector("#palette[open]");
  await page.keyboard.press("Escape");
  await page.waitForSelector("#palette", { state: "hidden" });
  assert.equal((await invoked(page, "hide_quick")).length, 0);
  await page.click("#plus");
  await page.keyboard.press("Escape");
  assert.equal((await invoked(page, "hide_quick")).length, 0);
  await page.focus("#prompt");
  await page.keyboard.press("Escape");
  await page.waitForFunction(() => calls.some(([name]) => name === "hide_quick"));
}));

await test("the commands of the main window do nothing in the quick chat", quick(async (page) => {
  await page.keyboard.press(`${mod}+Comma`);
  await page.evaluate(() => mockEmit("menu", "shortcuts"));
  assert.equal(await page.isVisible("dialog[open]"), false);
  assert.equal(await title(page), "Nova");
}));

await test("Desktop settings change the island and the keys, and ask for the permission to type", async (page) => {
  await openPane(page, "Desktop");
  await page.waitForSelector("text=Show your bots at the notch");
  await shot(page, "desktop-settings");
  assert.equal(await page.isVisible("text=Permission to type"), false);
  await page.click("text=Show your bots at the notch");
  await page.selectOption("[aria-label='Quick chat']", "option+space");
  await page.waitForSelector("text=⌥⇧Space takes a picture");
  await page.selectOption("[aria-label='Hold a key to type by voice']", "fn");
  await page.waitForSelector("text=Allow…");
  await page.waitForFunction(() => calls.some(([name]) => name === "ask_to_type"));
  await page.evaluate(() => { mockDesk.canType = true; window.dispatchEvent(new Event("focus")); });
  await page.waitForSelector("text=Allowed");
  await shot(page, "desktop-settings-fn");
  const [saved] = (await invoked(page, "set_settings")).slice(-1);
  assert.deepEqual([saved.settings.island, saved.settings.quick_keys, saved.settings.hold_key], [false, "option+space", "fn"]);
});

await test("on Linux, the Desktop settings name the command for the quick chat", async (page) => {
  await page.evaluate(() => { mockDesk.here = false; });
  await openPane(page, "Desktop");
  await page.waitForSelector("code >> text=crewdy quick");
  assert.equal(await page.isVisible("text=Show your bots at the notch"), false);
});

await test("the island shows only the notch, then the bot that works, then the one that needs you", island(async (page) => {
  await page.waitForFunction(() => calls.some(([name]) => name === "island_shape"));
  assert.deepEqual(await lastShape(page), { width: 180, height: 32 });
  await change(page, () => { mockState().history.NOVA.push({ time: 1, prompt: "Plan my week", answer: "" }); });
  await page.waitForSelector("#right .work", { state: "attached" });
  assert.deepEqual(await lastShape(page), { width: 260, height: 32 });
  await page.waitForTimeout(300);
  await shot(page, "island-works");
  await change(page, (ask) => { mockState().approvals = [ask]; }, approval);
  await page.waitForFunction(() => document.querySelector("#right .count")?.textContent === "1" && document.querySelector("#left img").src.includes("/G/"));
  await page.waitForTimeout(300);
  await shot(page, "island-needs");
  await change(page, () => { mockState().typing = true; });
  await page.waitForSelector("#left svg", { state: "attached" });
  await shot(page, "island-types");
}));

await test("the open island lists the bots, and a clear action gets its answer there", island(async (page) => {
  await change(page, (ask) => { mockState().approvals = [ask]; mockState().history.GROK = [{ id: 1, time: 1, prompt: "Test it", answer: "" }]; }, approval);
  await page.waitForSelector("#right .count", { state: "attached" });
  await page.hover("#island");
  await page.waitForSelector("text=cargo test --workspace");
  assert.equal(await page.isDisabled("text=Allow once"), true, "not in the first moment");
  await page.waitForSelector(".push.main:not(:disabled)");
  await page.waitForTimeout(300);
  await shot(page, "island-open");
  const { width, height } = await lastShape(page);
  const box = await page.locator("#island").boundingBox();
  assert.deepEqual([width, Math.round(height)], [400, Math.round(box.height)]);
  assert.equal(await page.$eval("#list", (node) => node.scrollWidth <= node.clientWidth), true);
  await page.click("text=Allow once");
  await page.waitForSelector(".ask", { state: "detached" });
  assert.deepEqual(await invoked(page, "decide_approval"), [{ id: "a1", decision: "once" }]);
  await page.click(".row >> text=Nova");
  assert.deepEqual(await invoked(page, "show_app"), [{ page: "NOVA" }]);
  await page.mouse.move(5, 430);
  await page.waitForSelector("#list", { state: "hidden" });
}));

for (const [name, more] of Object.entries({
  "a filled form": { has_file: true, title: "Fill in a form" },
  "a message": { sensitive: "message", title: "Send an email" },
  "a long command": { detail: "x".repeat(200) },
  "a text with private details": { warnings: ["Card number that ends in 1111"] } })) {
  await test(`the island gives no answer to ${name}`, island(async (page) => {
    await change(page, (ask) => { mockState().approvals = [ask]; }, { ...approval, ...more });
    await page.waitForSelector("#right .count", { state: "attached" });
    await page.hover("#island");
    await page.waitForSelector(".push.main:not(:disabled) >> text=Open in Crewdy");
    assert.equal(await page.isVisible("text=Allow once"), false);
    await page.click("text=Open in Crewdy");
    assert.deepEqual(await invoked(page, "show_app"), [{ page: "GROK" }]);
  }));
}

await test("on a screen with no notch, the island shows only when a bot has something", island(async (page) => {
  await page.waitForFunction(() => calls.some(([name]) => name === "island_shape"));
  await page.evaluate(() => mockEmit("island", { open: false, notch_width: 0, notch_height: 0 }));
  await page.waitForSelector("#island", { state: "hidden" });
  assert.deepEqual(await lastShape(page), { width: 0, height: 0 });
  await change(page, () => { mockState().speaking = "NOVA"; });
  await page.waitForSelector("#island", { state: "visible" });
  assert.deepEqual(await lastShape(page), { width: 72, height: 28 });
}));
