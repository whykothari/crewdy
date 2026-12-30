// What bots can reach, the usage, the Setup Checklist, and the voice extras, with the fake bridge.
import assert from "node:assert/strict";
import { test, shot, invoked, focused, openPane, mod } from "./page-kit.mjs";

const openGroup = async (page) => { await page.click('[data-group="access"] summary'); await page.waitForSelector("#profile .access-level"); };
const chosen = (page, box) => page.$eval(`${box} .access-level input:checked`, (node) => node.value);
const lines = (page) => page.$$eval("#access-lines li", (nodes) => nodes.map((node) => node.textContent));
const saved = async (page) => (await invoked(page, "set_sandbox")).filter(({ yes }) => yes).length;

await test("a bot gets its own access, and each thing that opens needs a yes", async (page) => {
  assert.equal(await page.textContent('[data-group="access"] summary'), "Configure accessStrict");
  await openGroup(page);
  assert.equal(await chosen(page, "#profile"), "same");
  assert.equal(await page.isVisible("#profile .access-folder, #profile .access-add"), false);
  await page.click("#profile [data-key=access-strict]");
  await page.waitForSelector("#profile [data-key=access-folder]");
  assert.equal(await page.isVisible("#access-sheet"), false, "the same level opens nothing");
  assert.equal(await page.isVisible("#profile .access-sites"), false, "Strict has no web sites");
  await page.click("#profile [data-key=access-standard]");
  await page.waitForSelector("#access-sheet[open]");
  assert.deepEqual(await lines(page), ["Commands can reach the web sites on the list."]);
  assert.equal(await page.textContent("#access-title"), "Let Nova reach more?");
  assert.equal(await focused(page), "Cancel");
  await shot(page, "access-confirm");
  await page.keyboard.press("Escape");
  await page.waitForFunction(() => document.querySelector("#profile .access-level input:checked")?.value === "strict");
  assert.equal(await saved(page), 0);
  await page.click("#profile [data-key=access-standard]");
  await page.click("#access-sheet >> text=Allow");
  await page.waitForSelector("#profile .access-sites");
  assert.equal(await saved(page), 1);
  assert.equal(await page.textContent('[data-group="access"] summary'), "Configure accessStandard");
  assert.equal(await page.evaluate(() => mockState().bots[1].sandbox), "strict", "Grok keeps the choice for all");
  await shot(page, "access-bot");
});

await test("a second change of the access waits for the first save, and nothing is lost", async (page) => {
  await page.evaluate(async () => { const { all } = await window.__TAURI__.core.invoke("sandbox", {}); await window.__TAURI__.core.invoke("set_sandbox", { bot: "NOVA", sandbox: { ...all, preset: "standard" }, yes: true }); mockEmit("changed"); });
  await openGroup(page);
  await page.waitForSelector("#profile .chip");
  // Both clicks come before the first answer of the core, and the person types on.
  await page.evaluate(() => {
    for (const site of ["github.com", "pypi.org"]) document.querySelector(`#profile [data-key="remove-${site}"]`).click();
  });
  await page.fill("#profile [data-key=access-site]", "docs.rs");
  await page.waitForFunction(() => !access.saving);
  const { own } = await page.evaluate(() => window.__TAURI__.core.invoke("sandbox", { bot: "NOVA" }));
  assert.deepEqual([own.preset, own.sites], ["standard", []]);
  assert.equal(await page.$$eval("#profile .chip", (nodes) => nodes.length), 0);
  assert.equal(await page.inputValue("#profile [data-key=access-site]"), "docs.rs");
  await page.evaluate(() => { document.querySelector("#profile [data-key=access-strict]").click(); document.querySelector("#profile [data-key=access-same]").click(); });
  await page.waitForFunction(() => !access.saving);
  assert.equal((await page.evaluate(() => window.__TAURI__.core.invoke("sandbox", { bot: "NOVA" }))).own, null, "the last choice holds");
});

await test("web sites and folders save, show the error of the core, and keep typed text", async (page) => {
  await page.evaluate(async () => { const { all } = await window.__TAURI__.core.invoke("sandbox", {}); await window.__TAURI__.core.invoke("set_sandbox", { bot: "NOVA", sandbox: { ...all, preset: "standard" }, yes: true }); mockEmit("changed"); });
  await openGroup(page);
  const site = "#profile [data-key=access-site]";
  await page.fill(site, "not a site");
  await page.press(site, "Enter");
  await page.waitForSelector("#profile .access [role=alert] >> text=Use a site such as example.com");
  assert.equal(await page.inputValue(site), "not a site");
  await page.fill(site, "docs.rs");
  await page.evaluate(() => mockEmit("changed"));
  await page.waitForTimeout(80);
  assert.equal(await page.inputValue(site), "docs.rs", "a refresh keeps the text");
  assert.equal(await focused(page), "access-site");
  await page.press(site, "Enter");
  await page.waitForSelector("#access-sheet[open]");
  assert.deepEqual(await lines(page), ["Commands can reach docs.rs."]);
  await page.click("#access-sheet >> text=Allow");
  await page.waitForSelector("#profile .chip >> text=docs.rs");
  assert.equal(await page.inputValue(site), "");
  const folder = "#profile [data-key=access-folder]";
  await page.fill(folder, "~/.ssh");
  await page.click("#profile [data-key=access-folder-add]");
  await page.waitForSelector("#profile [role=alert] >> text=holds keys or private data");
  await page.fill(folder, "/Users/me/Documents/Notes");
  await page.click("#profile [data-key=access-folder-add]");
  assert.deepEqual(await lines(page), ["The bot can read /Users/me/Documents/Notes."]);
  await page.click("#access-sheet >> text=Allow");
  await page.waitForSelector("#profile .access-path");
  await page.selectOption("#profile .access-folder select", "write");
  await page.waitForSelector("#access-lines >> text=change files in /Users/me/Documents/Notes");
  await page.click("#access-sheet >> text=Cancel");
  await page.waitForFunction(() => document.querySelector("#profile .access-folder select")?.value === "read");
  await page.evaluate(() => { window.mockFolder = "/Users/me/Work"; });
  await page.click("#profile >> text=Choose a folder…");
  await page.waitForSelector("#access-lines >> text=The bot can read /Users/me/Work.");
  await page.click("#access-sheet >> text=Allow");
  await page.waitForSelector(".access-path >> text=me/Work");
  await page.locator("#profile [data-key=access-folder-add]").scrollIntoViewIfNeeded();
  await shot(page, "access-lists");
  await page.click("[aria-label='Remove docs.rs']");
  await page.waitForFunction(() => ![...document.querySelectorAll("#profile .chip")].some((chip) => chip.textContent.includes("docs.rs")));
  assert.equal(await page.isVisible("#access-sheet"), false, "to close something needs no yes");
});

await test("Test it shows each check, and Reset its files asks first", async (page) => {
  await openGroup(page);
  await page.evaluate(() => { window.mockTestMs = 200; });
  await page.click("[data-key=access-test]");
  await page.waitForSelector("[data-key=access-test]:disabled >> text=Testing…");
  await page.waitForSelector(".access-result");
  assert.deepEqual(await page.$$eval(".access-result", (nodes) => nodes.map((node) => [...node.children].map((part) => part.textContent))), [
    ["Write in its own folder", "As set", "It works"], ["Read a private file of Crewdy", "As set", "The sandbox blocked it"], ["Reach example.com", "Not as set", "The command got through"]]);
  assert.equal(await page.textContent("#announcer"), "The test of Nova is done. 1 of 3 do not work as set.");
  await page.locator("[data-key=access-reset]").scrollIntoViewIfNeeded();
  await shot(page, "access-test");
  await page.evaluate(() => { window.mockTestError = "Claude Code is signed out."; });
  await page.click("[data-key=access-test]");
  await page.waitForSelector(".access .problem >> text=Claude Code is signed out.");
  await page.click("[data-key=access-reset]");
  await page.waitForSelector("#confirm[open]");
  assert.match(await page.textContent("#confirm-text"), /deletes every file in its own folder.*cannot undo/);
  await shot(page, "access-reset");
  await page.click("#confirm >> text=Cancel");
  assert.equal((await invoked(page, "reset_computer")).length, 0);
  await page.click("[data-key=access-reset]");
  await page.click("#confirm-ok");
  await page.waitForSelector("#toast >> text=Nova starts with an empty folder");
  assert.deepEqual(await invoked(page, "reset_computer"), [{ bot: "NOVA" }]);
});

await test("the window claims no limits that an agent does not have", async (page) => {
  await openGroup(page);
  const text = () => page.textContent("#profile .access");
  assert.match(await text(), /On every level: Claude Code can search the web.*connected apps have their own access/);
  await page.evaluate(() => { Object.assign(mockState().bots[0], { harness: "codex", harness_name: "Codex" }); mockEmit("changed"); });
  await page.waitForFunction(() => document.querySelector("#profile .access").textContent.includes("Codex can search the web"));
  await page.evaluate(() => { Object.assign(mockState().bots[0], { harness: "antigravity", harness_name: "Antigravity" }); mockEmit("changed"); });
  await page.waitForSelector("#profile .access-note >> text=these levels do not change them");
  assert.equal(await page.textContent('[data-group="access"] summary'), "Configure accessLimits of Antigravity");
  await shot(page, "access-antigravity");
});

await test("Settings has the access of all bots, and a later save does not bring the old one back", async (page) => {
  await openPane(page, "Access");
  await page.waitForSelector("#settings .access-level");
  assert.equal(await chosen(page, "#settings"), "strict");
  await page.click("#settings .access-level:has-text('Standard')");
  await page.waitForSelector("#access-sheet[open]");
  assert.equal(await page.textContent("#access-title"), "Let your bots reach more?");
  await page.click("#access-sheet >> text=Allow");
  await page.waitForSelector("#settings .access-sites");
  assert.deepEqual(await page.$$eval("#settings .line-button", (nodes) => nodes.map((node) => node.textContent)), ["NovaStandard", "GrokStandard"]);
  await shot(page, "settings-access");
  await page.press("#settings [data-key=access-site]", "Enter");
  assert.equal(await page.isVisible("#settings"), true, "Return in the box does not close Settings");
  await page.click("#settings-nav >> text=Listening");
  await page.click("#settings-body .switch >> nth=0");
  assert.equal(await page.evaluate(() => mockSettings().sandbox.preset), "standard");
  await page.click("#settings-nav >> text=Access");
  await page.click("#settings .line-button >> text=Grok");
  await page.waitForSelector("#profile .access-level");
  assert.equal(await page.isVisible("#settings"), false);
  assert.match(await page.textContent("#profile .access-level"), /Now Standard/);
});

await test("Usage shows the numbers of each plan, and says when there are none", async (page) => {
  await page.evaluate(() => { mockState().harnesses[2].status = "ready"; mockPlans.push({ id: "antigravity", name: "Antigravity", plan: "", limits: [], problem: "", checked: 1762884000 }); mockEmit("changed"); });
  await page.click("#corner");
  await page.click("#corner-menu >> text=Usage");
  await page.waitForSelector(".usage-limit");
  const cards = await page.$$eval(".usage-card", (nodes) => nodes.map((node) => node.textContent));
  assert.match(cards[0], /^Claude CodeMax planFrom Claude Code, .*5 hours12% usedStarts again .*Week62% used.*Week, Opus93% used.*Nova, Grok$/);
  assert.match(cards[1], /^CodexSigned out, so there are no numbers\.Run codex login in a terminal.*No bot uses it$/);
  assert.match(cards[2], /Not reportedAntigravity gives no numbers for this plan\./);
  const bar = page.getByRole("meter", { name: "Claude Code, Week", exact: true });
  assert.equal(await bar.getAttribute("aria-valuenow"), "62");
  assert.equal(await page.$$eval(".usage-limit.is-high", (nodes) => nodes.length), 1);
  await shot(page, "usage");
  await page.evaluate(() => { Object.assign(mockPlans[0], { limits: [], problem: "Claude Code is signed out. Run claude in a terminal and sign in, then try again." }); });
  await page.click("[data-key=usage-again]");
  await page.waitForSelector(".usage-card .problem >> text=Run claude in a terminal");
});

await test("the Setup Checklist counts what is left, and each fix button does its work", async (page) => {
  await page.keyboard.press(`${mod}+k`);
  await page.fill("#palette-input", "setup");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".check");
  assert.equal(await page.textContent("#setup-count"), "2 things need setup");
  assert.deepEqual(await page.$$eval(".check-head", (nodes) => nodes.map((node) => node.textContent)), ["Needs setup2", "Optional2", "Ready3"]);
  await shot(page, "setup");
  await page.click("[aria-label='Copy the command: Codex']");
  assert.deepEqual(await invoked(page, "copy_text"), [{ text: "codex login" }]);
  await page.click("[aria-label='Open the page: Antigravity']");
  assert.deepEqual(await invoked(page, "open_url"), [{ url: "https://antigravity.google" }]);
  assert.equal(await page.$$eval(".check.is-ready button", (nodes) => nodes.length), 0);
  await page.evaluate(() => { for (const check of mockChecks) if (check.status === "needs") check.status = "ready"; });
  await page.click("#setup-again");
  await page.waitForFunction(() => document.getElementById("setup-count").textContent === "Crewdy is ready");
  await page.click("[aria-label='Teach…: Grok']");
  await page.waitForSelector("#teach[open]");
  assert.equal(await page.textContent("#teach-title"), "Teach “Grok”");
  assert.equal(await page.isVisible("#setup"), false);
});

await test("the checklist gets the speech models and shows how far it is", async (page) => {
  await page.evaluate(() => { Object.assign(mockChecks[4], { status: "needs", detail: "Crewdy cannot hear wake names without them" }); });
  await page.click("#corner");
  await page.hover("#support-item");
  await page.click("#support-menu >> text=Setup Checklist");
  await page.click("[aria-label='Get the speech models: Speech models']");
  await page.waitForSelector(".check >> text=Starting…");
  const come = (fetch) => page.evaluate((next) => { mockState().models_fetch = next; mockEmit("changed"); }, fetch);
  await come({ done: 124000000, total: 310000000, problem: "" });
  await page.waitForSelector(".check >> text=124 of 310 MB");
  assert.equal(await page.getAttribute("#setup [role=progressbar]", "aria-valuenow"), "40");
  await shot(page, "setup-fetch");
  await come({ done: 0, total: 0, problem: "The download stopped" });
  await page.waitForSelector(".check >> text=The download stopped");
  await page.click("[aria-label='Try again: Speech models']");
  await page.waitForSelector(".check >> text=Starting…");
  await page.evaluate(() => { mockChecks[4].status = "ready"; });
  await come(null);
  await page.waitForSelector(".check.is-ready >> text=Speech models");
});

await test("an old voice model goes only after a second click, and then each name needs teaching", async (page) => {
  await page.evaluate(() => { mockChecks.splice(5, 0, { id: "voice-model", name: "Voice match", status: "needs", detail: "The voice model on this computer is old. With it, voice match is weak: other people can talk to your bots.", fix: "" }); });
  await page.click("#corner");
  await page.hover("#support-item");
  await page.click("#support-menu >> text=Setup Checklist");
  const replace = "[aria-label='Get the new model…: Voice match']";
  await page.click(replace);
  assert.match(await page.textContent("#confirm-text"), /forgets your voice and all wake names.*Record each wake name again.*bots, chats, and avatars stay/);
  await shot(page, "voice-model");
  await page.keyboard.press("Escape");
  assert.deepEqual(await invoked(page, "replace_voice_model"), [], "nothing happens before the second click");
  await page.click(replace);
  await page.click("#confirm-ok");
  await page.waitForSelector(".check >> text=Starting…");
  assert.equal((await invoked(page, "replace_voice_model")).length, 1);
  const come = (fetch) => page.evaluate((next) => { mockState().models_fetch = next; mockEmit("changed"); }, fetch);
  await come({ done: 15000000, total: 30000000, problem: "" });
  await page.waitForSelector(".check >> text=15 of 30 MB");
  await come({ done: 0, total: 0, problem: "The download stopped" });
  await page.waitForSelector(".check >> text=The download stopped");
  assert.ok(await page.isVisible(replace));
});

await test("the checklist offers one sentence, and then a second reading of it", async (page) => {
  await page.evaluate(() => {
    mockState().sentence = "The quick brown fox jumps over the lazy dog.";
    mockChecks.splice(5, 0, { id: "sentence", name: "Voice match", status: "optional", detail: "Crewdy knows your voice only from the wake names. Read one sentence aloud, and it knows you better.", fix: "" });
    mockEmit("changed");
  });
  await page.click("#corner");
  await page.hover("#support-item");
  await page.click("#support-menu >> text=Setup Checklist");
  await page.click("[aria-label='Record one sentence…: Voice match']");
  assert.equal(await page.textContent("#teach-sentence"), "The quick brown fox jumps over the lazy dog.");
  assert.equal(await page.textContent("#teach-cancel"), "Cancel");
  await page.click("#teach-start");
  await page.waitForFunction(() => document.getElementById("teach-start").textContent === "Done");
  assert.match(await page.textContent("#teach-status"), /knows your voice better/);
  await page.evaluate(() => { Object.assign(mockChecks[5], { id: "voice", status: "ready", detail: "Crewdy knows your voice from the wake names and one sentence" }); });
  await page.click("#teach-start");
  await page.waitForSelector(".check.is-ready >> text=one sentence");
  await page.click("[aria-label='Read the sentence again…: Voice match']");
  assert.ok(await page.isVisible("#teach-sentence"), "a bad reading is not for ever");
});

await test("the welcome page leads to the checklist, which starts with the first bot", async (page) => {
  await page.evaluate(() => { const state = mockState(); state.bots = []; state.page = ""; mockChecks.splice(5); mockEmit("changed"); });
  await page.click("text=Check Your Setup");
  await page.waitForSelector(".check >> text=Your first bot");
  assert.equal(await page.textContent("#setup-count"), "3 things need setup");
  await page.click("[aria-label='Add a bot: Your first bot']");
  await page.waitForSelector("#add-bot[open]");
});

await test("the top bar shows who speaks with Stop, and then who listens for the answer", async (page) => {
  assert.equal(await page.isVisible("#hush"), false);
  await page.evaluate(() => { mockState().speaking = "GROK"; mockEmit("changed"); });
  await page.waitForSelector("#hush:visible");
  assert.equal(await page.getAttribute("#hush", "aria-label"), "Grok speaks. Click to stop the voice.");
  await shot(page, "speaking");
  await page.click("#places [data-screen=tasks]");
  assert.equal(await page.isVisible("#hush"), true, "Stop shows on each screen");
  await page.click("#hush");
  await page.waitForSelector("#hush", { state: "hidden" });
  assert.equal((await invoked(page, "stop_speaking")).length, 1);
  await page.evaluate(() => { mockState().answering = "GROK"; mockEmit("changed"); });
  await page.waitForSelector("#listen-toggle.answers >> text=Grok listens for your answer");
  await shot(page, "answer");
  await page.evaluate(() => { mockState().answering = null; mockEmit("changed"); });
  await page.waitForFunction(() => document.querySelector("#listen-toggle .label").textContent === "Listening");
});

await test("Listening has the time for an answer and the cut-in", async (page) => {
  await openPane(page, "Listening");
  await page.selectOption("[aria-label='Answer with no wake name']", "20");
  await page.waitForFunction(() => mockSettings().follow_up_seconds === 20);
  await page.click("#settings-body .setting:has-text('Speak over a bot') .switch");
  await page.waitForFunction(() => mockSettings().cut_in === false);
  assert.equal(await page.isVisible("text=These two work only while"), false);
  await shot(page, "listening");
  await page.click("#settings-body .switch >> nth=0");
  await page.waitForSelector("text=These two work only while Crewdy listens for wake names.");
});

await test("an approval says what the person can say, only when it works", async (page) => {
  const hint = () => page.$$eval(".approval-say", (nodes) => nodes.map((node) => node.textContent));
  await page.evaluate(() => { mockReply("NOVA", "Hi"); return window.__TAURI__.core.invoke("send_prompt", { bot: "NOVA", text: "go" }).then(() => mockAsk("NOVA", "npm test")); });
  await page.waitForSelector(".approval-say");
  assert.deepEqual(await hint(), ["Or say “Nova, allow it” or “Nova, refuse”."]);
  await shot(page, "approval-say");
  await page.evaluate(() => { mockState().approvals[0].sensitive = "delete"; mockState().approvals[0].id = "other"; mockEmit("changed"); });
  await page.waitForSelector(".approval-say >> text=Click to allow this one. You can also say “Nova, refuse”.");
  await page.evaluate(() => { mockState().listening = false; mockState().approvals[0].id = "third"; mockEmit("changed"); });
  await page.waitForFunction(() => !document.querySelector(".approval-say"));
});

await test("the keyboard reaches each control of the access", async (page) => {
  await page.focus('[data-group="access"] summary');
  await page.keyboard.press("Enter");
  await page.waitForSelector("#profile .access-level");
  await page.focus("#profile [data-key=access-same]");
  await page.keyboard.press("ArrowDown");
  await page.waitForFunction(() => document.querySelector("#profile .access-level input:checked")?.value === "strict");
  await page.waitForSelector("#profile [data-key=access-folder]");
  assert.equal(await focused(page), "access-strict");
});

const tour = (name) => async (page) => {
  for (const pane of ["Access", "Usage", "Listening"]) {
    await openPane(page, pane);
    await page.waitForSelector({ Access: "#settings .access-level", Usage: ".usage-limit", Listening: "#settings .popup" }[pane]);
    await shot(page, `${name}-${pane.toLowerCase()}`);
    assert.ok(await page.$eval("#settings", (node) => node.scrollWidth <= node.clientWidth), `${pane} fits`);
    await page.click("#settings-done");
  }
  await page.evaluate(() => { mockState().speaking = "NOVA"; mockEmit("changed"); });
  await page.waitForSelector("#hush:visible");
  assert.ok(await page.$eval(".topbar", (node) => node.scrollWidth <= node.clientWidth), "the top bar fits");
  await page.evaluate(() => { mockState().speaking = null; mockState().answering = "NOVA"; mockEmit("changed"); });
  await page.waitForSelector("#listen-toggle.answers");
  await shot(page, `${name}-answer`);
  assert.ok(await page.$eval(".topbar", (node) => node.scrollWidth <= node.clientWidth), "the top bar fits");
  await page.click("#corner");
  await page.hover("#support-item");
  await page.click("#support-menu >> text=Setup Checklist");
  await page.waitForSelector(".check");
  await shot(page, `${name}-setup`);
};
await test("the new panes in dark", Object.assign(tour("dark"), { size: { width: 1180, height: 720 }, scheme: "dark" }));
await test("the new panes at 760 px", Object.assign(tour("small"), { size: { width: 760, height: 560 } }));
