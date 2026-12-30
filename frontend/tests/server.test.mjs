// Tests the Crewdy page against the real Rust core: each test starts `crewdy serve --test`, which has a temp
// data folder and the stub harness, and opens the page in a real browser. Nothing here is fake.
// Run: ./scripts/test-ui.sh. Set SHOTS to a folder to keep screenshots.
import { createRequire } from "node:module";
import { spawn } from "node:child_process";
import { rmSync } from "node:fs";
import { fileURLToPath } from "node:url";
import http from "node:http";
import path from "node:path";
import assert from "node:assert/strict";

const require = createRequire(import.meta.url);
const playwright = require("playwright");
const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "../..");
const binary = process.env.CREWDY_BIN ?? path.join(root, "target/debug/crewdy");
const shots = process.env.SHOTS;
const engine = process.argv[2] ?? "chromium";
// In WebKit a screenshot adds a style to the page, and the page policy refuses it. The test ignores that error
// while a screenshot is taken, and no other.
let shooting = false;
async function shot(page, name) {
  if (!shots) return;
  shooting = true;
  try { await page.screenshot({ path: path.join(shots, `server-${engine}-${name}.png`) }); } finally { shooting = false; }
}
const screenshotStyle = (text) => shooting && text.startsWith("Refused to apply a stylesheet");

// The token test opens a WebSocket from Node, which has one built in from Node.js 22.
if (typeof WebSocket !== "function") throw new Error("These tests need Node.js 22 or newer");

const browser = await playwright[engine].launch();
const results = [];

// Starts a server and waits for the line with the page address.
function serve() {
  return new Promise((resolve, reject) => {
    const child = spawn(binary, ["serve", "--test"], { stdio: ["ignore", "pipe", "pipe"] });
    const log = [];
    let out = "";
    child.stderr.on("data", (chunk) => log.push(...String(chunk).trim().split("\n")));
    child.stdout.on("data", (chunk) => {
      out += chunk;
      const page = out.match(/^Page: (.+)$/m)?.[1];
      const data = out.match(/^Data: (.+)$/m)?.[1];
      if (page && data) {
        const url = new URL(page);
        resolve({ child, log, page, data, port: Number(url.port), token: new URLSearchParams(url.hash.slice(1)).get("token") });
      }
    });
    child.on("error", reject);
    child.on("exit", (code) => reject(new Error(`crewdy serve stopped with ${code}: ${log.join(" | ")}`)));
  });
}

async function test(name, body) {
  const server = await serve();
  const context = await browser.newContext({ viewport: { width: 1180, height: 720 } });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(String(error)));
  page.on("console", (message) => { if (message.type() === "error" && !screenshotStyle(message.text())) errors.push(message.text()); });
  try {
    await body({ page, server });
    assert.deepEqual(errors, [], `page errors: ${errors.join(" | ")}`);
    results.push(["pass", name]);
  } catch (error) {
    await shot(page, `fail-${name.replaceAll(/\W+/g, "-")}`);
    results.push(["FAIL", name, `${error.message.split("\n").slice(0, 4).join(" | ")} | server: ${server.log.slice(-5).join(" | ")}`]);
  } finally {
    await context.close();
    server.child.kill();
    rmSync(server.data, { recursive: true, force: true });
  }
}

async function open(page, server) {
  await page.goto(server.page);
  await page.waitForSelector("text=Welcome to Crewdy");
}

async function addBot(page, name) {
  await page.click("text=Add Your First Bot");
  await page.waitForSelector("#add-bot[open]");
  await page.fill("#add-name", name);
  await page.click("#add-agents .agent:has-text('Test agent')");
  await page.click("#add-submit");
  // Teach needs the microphone, which test mode does not have.
  await page.waitForSelector("#teach[open]");
  await page.click("#teach-cancel");
  // The bot then speaks first. The tests go on with their own prompts.
  await page.waitForSelector(".message.latest .reply");
  await page.click("#interview button");
}

// Sends a raw HTTP request, so a test can set the Host and Origin headers that a browser sets itself.
function request(port, headers) {
  return new Promise((resolve, reject) => {
    http.get({ host: "127.0.0.1", port, path: "/", headers }, (response) => {
      response.resume();
      resolve(response.statusCode);
    }).on("error", reject);
  });
}

// Opens the WebSocket from Node and says whether the server answers with ready.
function hello(server, token) {
  return new Promise((resolve) => {
    const socket = new WebSocket(`ws://127.0.0.1:${server.port}/ws`);
    socket.addEventListener("open", () => socket.send(JSON.stringify({ token })));
    socket.addEventListener("message", ({ data }) => { socket.close(); resolve(JSON.parse(data).event === "ready"); });
    socket.addEventListener("close", () => resolve(false));
    socket.addEventListener("error", () => resolve(false));
  });
}

await test("a new install shows the welcome page from the real core", async ({ page, server }) => {
  await open(page, server);
  assert.equal(new URL(page.url()).hash, "", "the token leaves the address bar");
  await page.waitForSelector("text=Test mode: no microphone");
  await shot(page, "welcome");
  assert.ok(server.log.includes("view ok 0ms") || server.log.some((line) => line.startsWith("view ok")));
});

async function ask(page, text) {
  await page.fill("#prompt", text);
  await page.press("#prompt", "Enter");
  await page.waitForSelector(`.bubble.you >> text=${text}`);
}

await test("a new bot answers a typed prompt with the test agent", async ({ page, server }) => {
  await open(page, server);
  await addBot(page, "Nova");
  await ask(page, "Plan the launch");
  await page.waitForSelector(".message.latest .reply >> text=I am Nova, a test agent. You said: Plan the launch");
  assert.match(await page.textContent(".message.latest .meta"), /^Test agent · test-model · .+ · 10 tokens in, 5 out$/);
  await shot(page, "reply");
  assert.ok(server.log.some((line) => line.startsWith("send_prompt ok")));
});

await test("the chat and the bot stay after a reload", async ({ page, server }) => {
  await open(page, server);
  await addBot(page, "Nova");
  await page.fill("#prompt", "Remember this");
  await page.press("#prompt", "Enter");
  await page.waitForSelector(".reply >> text=You said: Remember this");
  await page.reload();
  await page.waitForSelector(".bubble.you >> text=Remember this");
  await page.waitForSelector(".reply >> text=You said: Remember this");
  assert.equal(await page.$eval("#title", (node) => node.textContent), "Nova");
});

await test("a command waits for approval, runs after Allow once, and leaves a receipt and a log line", async ({ page, server }) => {
  await open(page, server);
  await addBot(page, "Nova");
  await ask(page, "run touch notes.txt");
  await page.waitForSelector(".approval");
  assert.equal(await page.textContent(".approval-detail"), "touch notes.txt");
  assert.deepEqual(await page.$$eval(".approval button", (n) => n.map((b) => b.textContent)), ["Refuse", "Always allow this command", "Allow once"]);
  await shot(page, "approval");
  await page.click(".approval >> text=Allow once");
  await page.waitForSelector(".message.latest .reply >> text=Done");
  assert.equal(await page.textContent(".call-who"), "Allowed by you");
  await page.click("#corner");
  await page.click("#corner-menu >> text=Settings…");
  await page.click("#settings-nav >> text=Activity log");
  await page.waitForSelector(".log tbody tr");
  assert.match(await page.textContent(".log tbody"), /touch notes\.txt.*You/);
  await shot(page, "log");
});

await test("a refused command does not run, and a delete has no Always allow", async ({ page, server }) => {
  await open(page, server);
  await addBot(page, "Nova");
  await ask(page, "run rm notes.txt");
  await page.waitForSelector(".approval");
  assert.deepEqual(await page.$$eval(".approval button", (n) => n.map((b) => b.textContent)), ["Refuse", "Allow once"]);
  assert.match(await page.textContent(".approval-why"), /deletes something/);
  await page.click(".approval >> text=Refuse");
  await page.waitForSelector(".message.latest .reply >> text=I did not run it");
  assert.equal(await page.textContent(".call-status"), "Refused");
});

await test("Always allow makes a rule, which holds for this exact command only", async ({ page, server }) => {
  await open(page, server);
  await addBot(page, "Nova");
  await ask(page, "run touch one.txt");
  await page.click(".approval >> text=Always allow");
  await page.waitForSelector(".message.latest .reply >> text=Done");
  await ask(page, "run touch one.txt");
  await page.waitForFunction(() => document.querySelectorAll(".call-status").length === 2 && [...document.querySelectorAll(".reply")].filter((n) => n.textContent === "Done").length === 2);
  assert.equal(await page.locator(".call-who").nth(1).textContent(), "Allowed by a rule");
  await page.click("[data-group=rules] summary");
  assert.equal(await page.textContent(".rule-text"), "Run this command: touch one.txt");
});

await test("a slow reply streams, a second prompt waits, and Stop ends both", async ({ page, server }) => {
  await open(page, server);
  await addBot(page, "Nova");
  await ask(page, "slow");
  await page.waitForSelector(".live .reply >> text=word 3");
  await ask(page, "Next one");
  await page.waitForSelector(".queued");
  await shot(page, "stream");
  await page.click("#stop");
  await page.waitForFunction(() => document.querySelectorAll(".turn-error").length === 2);
  assert.match(await page.locator(".turn-error").first().textContent(), /You stopped this turn/);
  assert.ok(await page.isHidden("#stop"));
});

await test("a failed turn shows why, and Try again sends the prompt again", async ({ page, server }) => {
  await open(page, server);
  await addBot(page, "Nova");
  await ask(page, "fail");
  await page.waitForSelector(".turn-error >> text=The test agent failed on purpose");
  await shot(page, "failed");
  await page.click("#retry >> text=Try again");
  await page.waitForFunction(() => document.querySelectorAll(".turn-error").length === 2);
});

await test("Search finds a message in the real history, and the role stays after a reload", async ({ page, server }) => {
  await open(page, server);
  await addBot(page, "Nova");
  await ask(page, "Find the purple whale");
  await page.waitForSelector(".message.latest");
  await page.waitForFunction(() => !document.querySelector(".profile-editor input").disabled);
  await page.getByLabel("Role").fill("Whale expert");
  await page.click("#side-search");
  await page.waitForFunction(() => document.querySelector(".profile-state").textContent === "Saved");
  await page.keyboard.type("purple");
  await page.click("#palette-list li >> text=purple whale");
  await page.waitForSelector(".turn.found");
  await page.reload();
  await page.waitForFunction(() => document.querySelector(".profile-editor input")?.value === "Whale expert");
});

await test("a name that two bots share is refused by the core", async ({ page, server }) => {
  await open(page, server);
  await addBot(page, "Nova");
  await page.click("#side-add");
  await page.waitForSelector("#add-bot[open]");
  await page.fill("#add-name", "Nova");
  await page.click("#add-submit");
  await page.waitForSelector("#add-error:not([hidden])");
  assert.ok(server.log.some((line) => line.startsWith("add_bot error")));
});

await test("the server refuses a wrong token, another origin, and another host", async ({ server }) => {
  assert.equal(await hello(server, server.token), true, "the right token");
  assert.equal(await hello(server, "wrong"), false, "a wrong token");
  assert.equal(await request(server.port, { Host: `127.0.0.1:${server.port}` }), 200);
  assert.equal(await request(server.port, { Host: `evil.example:${server.port}` }), 403);
  assert.equal(await request(server.port, { Host: `127.0.0.1:${server.port}`, Origin: "https://evil.example" }), 403);
});

// Sends many commands at once on one socket and returns the replies in order.
function calls(server, requests) {
  return new Promise((resolve, reject) => {
    const socket = new WebSocket(`ws://127.0.0.1:${server.port}/ws`);
    const replies = new Map();
    socket.addEventListener("open", () => socket.send(JSON.stringify({ token: server.token })));
    socket.addEventListener("message", ({ data }) => {
      const message = JSON.parse(data);
      if (message.event === "ready") return requests.forEach(([cmd, args], i) => socket.send(JSON.stringify({ id: i + 1, cmd, args })));
      if (message.event) return;
      replies.set(message.id, message);
      if (replies.size === requests.length) { socket.close(); resolve(requests.map((_, i) => replies.get(i + 1))); }
    });
    socket.addEventListener("error", reject);
  });
}

await test("commands at the same time do not break state.json", async ({ server }) => {
  const names = ["Ada", "Bo", "Cy", "Dee", "Eli", "Fay", "Gus", "Hal", "Ivy", "Jo"];
  const added = await calls(server, names.map((name) => ["add_bot", { name, harness: "stub" }]));
  assert.deepEqual(added.map((reply) => reply.error), names.map(() => undefined));
  const [view] = await calls(server, [["view", {}]]);
  assert.deepEqual(view.ok.bots.map((bot) => bot.name).sort(), names);
});

const tab = (page, name) => page.click(`#profile [data-key="tab-${name}"]`);

await test("a new bot speaks first, and Skip ends the interview for good", async ({ page, server }) => {
  await open(page, server);
  await addBot(page, "Nova");
  assert.equal(await page.locator(".bubble.you").count(), 0, "the interview has no prompt bubble");
  assert.match(await page.textContent(".message.latest .reply"), /^I am Nova, a test agent/);
  await page.reload();
  await page.waitForSelector(".message.latest");
  assert.ok(await page.isHidden("#interview"), "a reload does not ask again");
  assert.equal(server.log.filter((line) => line.startsWith("start_interview ok")).length, 1);
});

await test("a memory is added, edited, turned off, and deleted, and stays after a reload", async ({ page, server }) => {
  await open(page, server);
  await addBot(page, "Nova");
  await tab(page, "Memories");
  await page.getByLabel("Add a memory").fill("Likes window seats");
  await page.click(".memory-form button");
  await page.waitForSelector(".item-text >> text=Likes window seats");
  await page.click("[aria-label='Edit: Likes window seats']");
  await page.fill("[data-key=memory-edit]", "Likes aisle seats");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".item-text >> text=Likes aisle seats");
  await page.click(".item .switch");
  await page.waitForSelector(".item.is-off");
  await page.reload();
  await page.waitForSelector(".item.is-off >> text=Likes aisle seats");
  await shot(page, "memories");
  await page.click("[aria-label='Delete: Likes aisle seats']");
  await page.click("#confirm-ok");
  await page.waitForSelector("text=Nova knows nothing about you yet");
});

await test("a routine is saved, runs now, and shows its run in the details and in the chat", async ({ page, server }) => {
  await open(page, server);
  await addBot(page, "Nova");
  await tab(page, "Routines");
  await page.click("text=New routine…");
  await page.fill("#routine-name", "Morning plan");
  await page.fill("#routine-instruction", "run touch plan.txt");
  await page.selectOption("[aria-label='How often']", "custom");
  await page.fill("[aria-label=Schedule]", "0 25 * * *");
  await page.click("#routine >> text=Save");
  await page.waitForFunction(() => /outside 0 to 23/.test(document.getElementById("routine-error").textContent));
  await page.selectOption("[aria-label='How often']", "weekdays");
  await page.fill("#routine-when [type=time]", "07:30");
  await page.click("#routine >> text=Save");
  await page.waitForSelector(".item >> text=/Weekdays at 0?7:30/");
  assert.match(await page.textContent(".item"), /Next run: /);
  await page.click("[aria-label='Run Morning plan now']");
  await page.click(".approval >> text=Refuse");
  await page.waitForSelector(".run-status >> text=Done");
  assert.match(await page.textContent(".runs li"), /You started it/);
  assert.equal(await page.textContent(".routine-line"), "Routine: Morning plan");
  await shot(page, "routine");
  await page.click("[aria-label='Edit Morning plan']");
  await page.fill("#routine-instruction", "fail");
  await page.click("#routine >> text=Save");
  await page.waitForFunction(() => document.querySelector(".item .clamp").textContent === "fail");
  await page.click("[aria-label='Run Morning plan now']");
  await page.waitForSelector(".run-status.no >> text=Failed");
  await page.click(".runs >> text=Try again");
  await page.waitForSelector("#confirm[open] >> text=No tool ran before it stopped.");
  await page.click("#confirm-ok");
  await page.waitForFunction(() => document.querySelectorAll(".run-status.no").length === 2);
  assert.match(await page.locator(".runs li").first().textContent(), /Tried again/);
});

await test("a mascot color stays after a reload, and Delete also removes the routines of the bot", async ({ page, server }) => {
  await open(page, server);
  await addBot(page, "Nova");
  await page.click(".photo");
  assert.equal(await page.locator(".color input").count(), 16);
  await page.getByLabel("Ochre").check({ force: true });
  await shot(page, "mascot");
  await page.click(".editor-buttons >> text=Set Avatar");
  await page.waitForSelector(".who img[src='brand/mascot/N/ochre.webp']");
  await page.reload();
  await page.waitForSelector(".who img[src='brand/mascot/N/ochre.webp']");
  assert.ok(await page.$eval(".who img", async (image) => { await image.decode(); return image.naturalWidth === 256; }), "the server serves the image");
  const [{ ok: view }] = await calls(server, [["view", {}]]);
  await calls(server, [["save_routine", { routine: { id: 0, bot: view.page, name: "Plan", instruction: "Plan", schedule: "0 8 * * *", on: true } }]]);
  assert.equal((await calls(server, [["list_routines", { bot: null }]]))[0].ok.length, 1);
  await page.click("nav button[data-bot]", { button: "right" });
  await page.click("#bot-menu >> text=Delete");
  await page.click("#confirm-ok");
  await page.waitForSelector("text=Welcome to Crewdy");
  assert.deepEqual((await calls(server, [["list_routines", { bot: null }]]))[0].ok, []);
});

await browser.close();
for (const [status, name, why] of results) console.log(`${status}  ${name}${why ? `: ${why}` : ""}`);
const failed = results.filter(([status]) => status === "FAIL").length;
console.log(`server ${engine}: ${results.length - failed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);
