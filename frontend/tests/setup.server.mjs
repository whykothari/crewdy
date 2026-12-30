// What bots can reach, the Setup Checklist, and the voice extras against the real core.
import assert from "node:assert/strict";
import { mkdirSync, readFileSync, readdirSync, rmdirSync, truncateSync, writeFileSync } from "node:fs";
import path from "node:path";
import { test, shot, mod, open, call, crew, openCrew, until, say } from "./server-kit.mjs";

const settingsKey = `${mod}+Comma`;
const openPane = async (page, name) => { await page.keyboard.press(settingsKey); await page.click(`#settings-nav >> text=${name}`); };
const lines = (page) => page.$$eval("#access-lines li", (nodes) => nodes.map((node) => node.textContent));

// The window takes no second change of the access while it saves the first.
const saved = (page) => page.waitForFunction(() => !access.saving);

await test("a bot reaches more only after a yes, and another bot keeps its limits", async ({ page, server }) => {
  const [nova, rex] = await openCrew(page, server, "Nova", "Rex");
  await page.click(`#assistants [data-bot="${nova}"]`);
  await page.click('[data-group="access"] summary');
  await page.click("[data-key=access-standard]");
  await page.waitForSelector("#access-sheet[open]");
  assert.deepEqual(await lines(page), ["Commands can reach the web sites on the list."]);
  assert.equal((await call(server, "sandbox", { bot: nova })).own, null, "nothing changes before the yes");
  await page.click("#access-sheet >> text=Allow");
  await page.waitForSelector("#profile .access-sites >> text=github.com >> nth=0");
  await saved(page);
  await page.fill("#profile [data-key=access-site]", "https://Docs.rs/serde");
  await page.press("#profile [data-key=access-site]", "Enter");
  await page.waitForSelector("#access-lines >> text=Commands can reach docs.rs.");
  await page.click("#access-sheet >> text=Allow");
  await page.waitForSelector("#profile .chip >> text=docs.rs");
  await saved(page);
  await page.fill("#profile [data-key=access-folder]", "/");
  await page.press("#profile [data-key=access-folder]", "Enter");
  await page.waitForSelector("#profile [role=alert] >> text=Pick a smaller folder");
  await saved(page);
  await shot(page, "access");
  const notes = `${server.data}-notes`;
  mkdirSync(notes);
  await page.fill("#profile [data-key=access-folder]", notes);
  await page.press("#profile [data-key=access-folder]", "Enter");
  await page.click("#access-sheet >> text=Allow");
  await page.waitForSelector("#profile .access-path");
  await saved(page);
  rmdirSync(notes);
  const { own } = await call(server, "sandbox", { bot: nova });
  assert.deepEqual([own.preset, own.sites.includes("docs.rs"), own.folders.length, own.folders[0].write], ["standard", true, 1, false]);
  const { bots } = await call(server, "view");
  assert.equal(bots.find((bot) => bot.id === rex).sandbox, "strict");
  await page.click("[data-key=access-same]");
  await until(() => call(server, "sandbox", { bot: nova }), (found) => found.own === null);
});

await test("the choice for all bots holds after another setting changes", async ({ page, server }) => {
  await openCrew(page, server, "Nova");
  await openPane(page, "Access");
  await page.click("#settings [data-key=access-open]");
  await page.waitForSelector("#access-lines >> text=read your files and reach every web site");
  await page.click("#access-sheet >> text=Allow");
  await page.waitForSelector("#settings .line-button >> text=Open");
  await saved(page);
  await page.click("#settings [data-key=access-strict]");
  await page.waitForSelector("#settings .line-button >> text=Strict");
  assert.equal(await page.isVisible("#access-sheet"), false);
  await page.click("#settings-nav >> text=Listening");
  await page.selectOption("[aria-label='Answer with no wake name']", "20");
  await until(() => call(server, "settings"), (values) => values.follow_up_seconds === 20);
  const values = await call(server, "settings");
  assert.equal(values.sandbox.preset, "strict");
  await call(server, "set_settings", { settings: { ...values, sandbox: { ...values.sandbox, preset: "open" } } }).catch(() => {});
  assert.equal((await call(server, "settings")).sandbox.preset, "strict", "a save of the settings opens nothing");
});

await test("Test it says what the agent did not run, and Reset deletes the files of the bot only", async ({ page, server }) => {
  const [nova, rex] = await openCrew(page, server, "Nova", "Rex");
  await page.click(`#assistants [data-bot="${nova}"]`);
  await say(server, nova, "hello");
  await say(server, rex, "hello");
  const files = (id) => path.join(server.data, "bots", id, "files");
  for (const id of [nova, rex]) writeFileSync(path.join(files(id), "notes.md"), "x");
  await page.click('[data-group="access"] summary');
  await page.click("[data-key=access-test]");
  await page.waitForSelector(".access-result >> text=The agent did not run this command >> nth=2");
  await page.click("[data-key=access-reset]");
  await page.click("#confirm-ok");
  await page.waitForSelector("#toast >> text=Nova starts with an empty folder");
  assert.equal(readdirSync(path.join(server.data, "bots", nova)).includes("files"), false);
  assert.deepEqual(readdirSync(files(rex)), ["notes.md"]);
  await page.waitForSelector(".bubble.you >> text=hello");
});

await test("the Setup Checklist shows the real state of this computer", async ({ page, server }) => {
  await open(page, server);
  await page.click("text=Check Your Setup");
  await page.waitForSelector(".check >> text=Your first bot");
  await page.waitForSelector(".check.is-ready >> text=Test agent");
  await page.waitForSelector(".check.is-needs >> text=Test mode has no microphone");
  await shot(page, "setup");
  await page.click("#setup >> text=Done");
  await crew(server, "Nova");
  await page.waitForSelector("nav .row");
  await page.click("#corner");
  await page.hover("#support-item");
  await page.click("#support-menu >> text=Setup Checklist");
  await page.waitForSelector(".check >> text=It answers typed prompts, and has no wake name yet");
  assert.equal(await page.isVisible("text=Your first bot"), false);
});

await test("the checklist finds an old voice model, and a voice print with no sentence", async ({ page, server }) => {
  await crew(server, "Nova");
  const models = path.join(server.data, "models");
  mkdirSync(path.join(models, "sherpa-onnx-streaming-zipformer-en-2023-06-26"), { recursive: true });
  writeFileSync(path.join(models, "silero_vad.onnx"), "");
  const model = (size) => { writeFileSync(path.join(models, "3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx"), ""); truncateSync(path.join(models, "3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx"), size); };
  const file = path.join(server.data, "state.json");
  const state = () => JSON.parse(readFileSync(file, "utf8"));
  model(29596978);
  writeFileSync(file, JSON.stringify({ ...state(), words: [{ name: "NOVA", threshold: 0.3 }], voice: [1, 0] }));
  assert.equal((await call(server, "view")).sentence, null, "an old model goes first");
  await page.goto(server.page);
  await page.waitForSelector("nav .row");
  await page.click("#corner");
  await page.hover("#support-item");
  await page.click("#support-menu >> text=Setup Checklist");
  await page.click("[aria-label='Get the new model…: Voice match']");
  await page.click("#confirm-ok");
  await page.waitForSelector(".toast >> text=Test mode gets no speech models");
  assert.deepEqual([state().voice, state().words.length], [[1, 0], 1], "a download that did not come changes nothing");
  model(29596979);
  await page.click("#setup-again");
  await page.waitForSelector("[aria-label='Record one sentence…: Voice match']");
  await page.waitForSelector(`.check.is-ready >> text=Nova`);
  assert.match((await call(server, "view")).sentence, /quick brown fox/);
});

await test("Usage shows the plan of the agent that a bot uses, and asks no other agent", async ({ page, server }) => {
  await openCrew(page, server, "Nova");
  await openPane(page, "Usage");
  const card = page.locator(".usage-card", { hasText: "Test agent" });
  await card.locator("text=62% used").waitFor();
  assert.match(await card.textContent(), /Test plan.*Week.*Starts again.*Nova/s);
  await shot(page, "usage");
  assert.deepEqual((await call(server, "usage")).map((found) => found.name), ["Test agent"]);
});
