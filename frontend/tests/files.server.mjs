// Files in a prompt, the files that a bot made, and the model of a bot, with the real core and the test agent.
import { randomFillSync } from "node:crypto";
import { existsSync, readFileSync, readdirSync, symlinkSync } from "node:fs";
import path from "node:path";
import { deflateSync } from "node:zlib";
import assert from "node:assert/strict";
import { ask, call, crew, ended, openCrew, say, shot, tab, test, turns, until } from "./server-kit.mjs";

// A PNG with one color, with a true checksum on each part, or a browser would not show it. Noise does not get smaller, so it
// makes a large file.
const crcs = Array.from({ length: 256 }, (_, n) => { for (let k = 0; k < 8; k += 1) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1; return n >>> 0; });
const crc = (bytes) => { let sum = 0xffffffff; for (const byte of bytes) sum = crcs[(sum ^ byte) & 255] ^ (sum >>> 8); return (sum ^ 0xffffffff) >>> 0; };
const part = (kind, data) => {
  const body = Buffer.concat([Buffer.from(kind), data]);
  const [size, sum] = [Buffer.alloc(4), Buffer.alloc(4)];
  size.writeUInt32BE(data.length);
  sum.writeUInt32BE(crc(body));
  return Buffer.concat([size, body, sum]);
};
function png(width, height, color, noise = false) {
  const head = Buffer.alloc(13);
  head.writeUInt32BE(width, 0);
  head.writeUInt32BE(height, 4);
  head.set([8, 2], 8);
  const lines = Buffer.alloc((width * 3 + 1) * height);
  if (noise) randomFillSync(lines);
  // The first byte of each line is its filter, and 0 is none.
  for (let y = 0; y < height; y += 1) {
    const start = y * (width * 3 + 1);
    lines[start] = 0;
    if (!noise) for (let x = 0; x < width * 3; x += 1) lines[start + 1 + x] = color[x % 3];
  }
  return Buffer.concat([Buffer.from("89504e470d0a1a0a", "hex"), part("IHDR", head), part("IDAT", deflateSync(lines, { level: 1 })), part("IEND", Buffer.alloc(0))]);
}
// The smallest PDF with one line of text.
function pdf(words) {
  const text = `BT /F1 24 Tf 40 100 Td (${words}) Tj ET`;
  const parts = ["<</Type/Catalog/Pages 2 0 R>>", "<</Type/Pages/Kids[3 0 R]/Count 1>>",
    "<</Type/Page/Parent 2 0 R/MediaBox[0 0 400 200]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>",
    `<</Length ${text.length}>>stream\n${text}\nendstream`, "<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>"];
  let out = "%PDF-1.4\n";
  const places = parts.map((body, index) => { const at = out.length; out += `${index + 1} 0 obj${body}endobj\n`; return at; });
  const table = out.length;
  out += `xref\n0 6\n0000000000 65535 f \n${places.map((at) => `${String(at).padStart(10, "0")} 00000 n \n`).join("")}trailer<</Size 6/Root 1 0 R>>\nstartxref\n${table}\n%%EOF`;
  return Buffer.from(out);
}
const SOFA = png(320, 200, [71, 103, 188]);
const filesOf = (server, bot) => path.join(server.data, "bots", bot, "files");
const attach = (page, ...files) => page.setInputFiles("#attach-file", files.map(([name, buffer]) => ({ name, mimeType: "", buffer })));
const draft = (server, name, bytes) => call(server, "attach_file", { name, data: Buffer.from(bytes).toString("base64") });
const last = async (server, chat) => (await until(() => turns(server, chat), ended)).at(-1);
const error = (promise) => promise.then(() => "no error", (error) => error.message);
const loaded = (page, selector) => page.waitForFunction((selector) => document.querySelector(selector)?.naturalWidth > 0, selector);

await test("a picture, a PDF, and a long text reach the agent, and stay with the prompt", async ({ page, server }) => {
  const [ada] = await openCrew(page, server, "Ada");
  await attach(page, ["My sofa (1).png", SOFA], ["plan.pdf", pdf("Ship on Friday")], ["long.txt", Buffer.from("word ".repeat(3000))]);
  await loaded(page, ".attached-picture img");
  await ask(page, "What do you see");
  await page.waitForSelector(".message.them:not(.live) >> text=I see image/png");
  await loaded(page, ".message.you .thumb img");
  const { attached, prompt } = await last(server, ada);
  assert.equal(prompt, "What do you see");
  assert.deepEqual(attached.map(({ path, kind }) => [path, kind]), [["attached/My-sofa-1.png", "picture"], ["attached/plan.pdf", "pdf"], ["attached/long.txt", "text"]]);
  assert.deepEqual(readFileSync(path.join(filesOf(server, ada), "attached/My-sofa-1.png")), SOFA);
  assert.deepEqual(readdirSync(path.join(server.data, "drafts")), []);
  // The test agent reads no PDF, so it gets the text.
  await ask(page, "read attached/plan.pdf.txt");
  await page.waitForSelector(".reply >> text=Ship on Friday");
  await shot(page, "files-attached");
  await page.reload();
  await loaded(page, ".message.you .thumb img");
});

await test("a file of almost 10 MB goes through, and a larger one does not", async ({ page, server }) => {
  const [ada] = await openCrew(page, server, "Ada");
  const large = png(1900, 1700, [0, 0, 0], true);
  assert.ok(large.length > 9_000_000 && large.length < 10 * 1024 * 1024, `${large.length} bytes`);
  await attach(page, ["large.png", large]);
  await loaded(page, ".attached-picture img");
  await page.click("#voice");
  await loaded(page, ".message.you .thumb img");
  const turn = await last(server, ada);
  assert.deepEqual([turn.prompt, turn.attached[0].size], ["", large.length]);
  // An agent keeps each picture for the next turns too, so a large one stays in the folder.
  assert.ok(!turn.answer.includes("I see image/png"), turn.answer);
  assert.equal(await error(draft(server, "huge.txt", Buffer.alloc(10 * 1024 * 1024 + 1, 97))), "huge.txt is larger than 10 MB");
});

await test("the core trusts the bytes and not the name, and each path stays in the folder", async ({ server }) => {
  const [ada] = await crew(server, "Ada");
  assert.match(await error(draft(server, "photo.png", [77, 90, 0, 1])), /^Crewdy cannot attach photo\.png\./);
  const renamed = await draft(server, "../../notes.txt", SOFA);
  assert.deepEqual([renamed.name, renamed.kind], ["notes-txt.png", "picture"]);
  assert.equal(await error(call(server, "send_prompt", { bot: ada, text: "Hi", files: ["../state.json"] })), "Attach the file again");
  assert.match(await error(call(server, "send_prompt", { bot: ada, text: "Hi", files: Array(9).fill(renamed.id) })), /up to 8 files/);
  await call(server, "drop_attachment", { id: renamed.id });
  assert.equal(await error(call(server, "send_prompt", { bot: ada, text: "Hi", files: [renamed.id] })), "Attach the file again");
  assert.equal((await turns(server, ada)).filter((turn) => turn.prompt === "Hi").length, 0);
  await say(server, ada, "write a.md hello");
  symlinkSync(path.join(server.data, "state.json"), path.join(filesOf(server, ada), "link.json"));
  for (const bad of ["../../../state.json", path.join(server.data, "state.json"), "link.json", ""]) {
    for (const command of ["view_file", "show_file", "save_file"]) assert.match(await error(call(server, command, { bot: ada, path: bad })), /is not in the folder of this bot/, `${command} ${bad}`);
  }
  assert.equal((await call(server, "view_file", { bot: ada, path: "a.md" })).text, "hello");
});

await test("in a group each bot that gets the prompt can read the file", async ({ server }) => {
  const [ada, rex, sam] = await crew(server, "Ada", "Rex", "Sam");
  const group = await call(server, "save_chat", { chat: { kind: "group", name: "Trip", bots: [ada, rex, sam] } });
  const { id } = await draft(server, "sofa.png", SOFA);
  await call(server, "send_prompt", { bot: group, text: "@Ada and @Rex, look", files: [id] });
  const list = await until(() => turns(server, group), (list) => list.length === 2 && ended(list));
  assert.ok(list.every((turn) => turn.attached[0].path === "attached/sofa.png" && turn.answer.includes("I see image/png")), JSON.stringify(list));
  assert.deepEqual([ada, rex, sam].map((bot) => existsSync(path.join(filesOf(server, bot), "attached/sofa.png"))), [true, true, false]);
  // The copies go with the chat.
  await call(server, "remove_chat", { chat: group });
  assert.deepEqual([ada, rex].map((bot) => existsSync(path.join(filesOf(server, bot), "attached/sofa.png"))), [false, false]);
});

await test("a prompt goes again with its files", async ({ page, server }) => {
  const [ada] = await openCrew(page, server, "Ada");
  await attach(page, ["sofa.png", SOFA]);
  await loaded(page, ".attached-picture img");
  await page.click("#voice");
  await page.waitForSelector(".message.them:not(.live) >> text=I see image/png");
  await page.locator(".message.you").hover();
  await page.click('.message.you .act[title="Send again"]');
  await page.waitForFunction(() => document.querySelectorAll(".message.you .thumb").length === 2);
  assert.equal((await last(server, ada)).attached[0].path, "attached/sofa-2.png");
});

await test("the files that a bot made show below its answer and in the details", async ({ page, server }) => {
  const [ada] = await openCrew(page, server, "Ada");
  await say(server, ada, `write site/hero.png base64:${png(640, 400, [192, 80, 37]).toString("base64")}`);
  await loaded(page, ".made .thumb img");
  await say(server, ada, "write site/index.html <h1>Sofa shop</h1><script>alert(1)</script>");
  await page.click('.made .file-chip[title="site/index.html"]');
  await page.waitForSelector("#file-view pre >> text=<script>alert(1)</script>");
  await shot(page, "files-preview");
  await page.click("#file-view >> text=/Show in (Finder|folder)/");
  await until(async () => server.log, (log) => log.some((line) => line.startsWith("show in folder: ") && line.endsWith("site/index.html")));
  await page.click("#file-view >> text=Save a copy");
  await page.waitForSelector("#file-view >> text=Saved as");
  await page.click("#file-view >> text=Save a copy");
  const saved = await page.waitForSelector("#file-view >> text=index-2.html");
  assert.match(readFileSync((await saved.textContent()).replace("Saved as ", ""), "utf8"), /Sofa shop/);
  await page.click("#file-view .default");
  // A turn that changes nothing has no files.
  await say(server, ada, "Hello");
  assert.deepEqual((await turns(server, ada)).at(-1).made, []);
  await page.click('#profile [data-group="files"] summary');
  await page.waitForSelector('#profile [data-group="files"] .line-button >> text=hero.png');
  await page.$eval('#profile [data-group="files"]', (node) => node.scrollIntoView({ block: "nearest" }));
  await shot(page, "files-made");
  // What a bot made stays when its chat goes.
  await call(server, "clear_history", {});
  assert.ok(existsSync(path.join(filesOf(server, ada), "site/index.html")));
});

await test("a bot answers with its own model until it goes back to the default", async ({ page, server }) => {
  const [ada] = await openCrew(page, server, "Ada");
  const choice = (label) => page.locator(`#profile .models select[aria-label="${label}"]`);
  await page.waitForFunction(() => document.querySelector(".models select:not(:disabled)"));
  assert.deepEqual(await choice("Model").locator("option").allTextContents(), ["Default of Test agent", "Test Large", "Test Small"]);
  await choice("Model").selectOption("test-large");
  await until(() => call(server, "view"), (view) => view.bots[0].model === "test-large");
  await page.waitForFunction(() => document.querySelector('.models select[aria-label="Effort"] option[value="medium"]'));
  await choice("Effort").selectOption("medium");
  await until(() => call(server, "view"), (view) => view.bots[0].effort === "medium");
  assert.equal((await say(server, ada, "Hello")).model, "test-large medium");
  await page.$eval("#profile .models", (node) => node.scrollIntoView({ block: "nearest" }));
  await shot(page, "files-model");
  await choice("Model").selectOption("test-small");
  await page.waitForSelector(".models >> text=Not for this model");
  assert.equal((await say(server, ada, "Hello")).model, "test-small");
  await choice("Model").selectOption("");
  await until(() => call(server, "view"), (view) => view.bots[0].model === "");
  assert.equal((await say(server, ada, "Hello")).model, "test-model");
});

await test("a model that is gone fails with a clear line", async ({ page, server }) => {
  const [ada] = await openCrew(page, server, "Ada");
  await call(server, "set_model", { bot: ada, model: "old-one", effort: "" });
  await page.waitForSelector(".models option:checked >> text=old-one (not offered now)", { state: "attached" });
  const turn = await say(server, ada, "Hello");
  assert.equal(turn.status, "failed");
  assert.match(turn.error, /old-one/);
  await page.waitForSelector(".turn-error >> text=old-one");
  await shot(page, "files-model-gone");
  for (const bad of ["--model", "a b", "x;y"]) assert.equal(await error(call(server, "set_model", { bot: ada, model: bad, effort: "" })), "This is not the name of a model");
  await call(server, "set_harness", { bot: ada, harness: "codex" });
  assert.equal((await call(server, "view")).bots[0].model, "");
});
