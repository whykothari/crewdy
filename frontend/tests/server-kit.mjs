// The helpers of the tests against the real Rust core: each test starts `crewdy serve --test`, which has a temp
// data folder and the stub harness, and opens the page in a real browser. Nothing here is fake.
import { createRequire } from "node:module";
import { spawn } from "node:child_process";
import { rmSync } from "node:fs";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import path from "node:path";
import assert from "node:assert/strict";

const require = createRequire(import.meta.url);
const playwright = require("playwright");
const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "../..");
export const binary = process.env.CREWDY_BIN ?? path.join(root, "target/debug/crewdy");
const shots = process.env.SHOTS;
export const engine = process.argv[3];
// In WebKit a screenshot adds a style to the page, and the page policy refuses it. The test ignores that error
// while a screenshot is taken, and no other.
let shooting = false;
export async function shot(page, name) {
  if (!shots) return;
  shooting = true;
  try { await page.screenshot({ path: path.join(shots, `server-${engine}-${name}.png`) }); } finally { shooting = false; }
}
const screenshotStyle = (text) => shooting && text.startsWith("Refused to apply a stylesheet");

// The token test opens a WebSocket from Node, which has one built in from Node.js 22.
if (typeof WebSocket !== "function") throw new Error("These tests need Node.js 22 or newer");

export const browser = await playwright[engine].launch();
// The page picks its keys from the name of the browser. WebKit calls itself a Mac on Linux too.
const probe = await browser.newPage();
const mac = await probe.evaluate(() => navigator.userAgent.includes("Mac"));
export const mod = mac ? "Meta" : "Control";
await probe.close();
const results = [];

// Starts a server and waits for the line with the page address. `more` has environment variables, such as the time zone.
export function serve(more = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(binary, ["serve", "--test"], { stdio: ["ignore", "pipe", "pipe"], env: { ...process.env, ...more } });
    const log = [];
    let out = "";
    // A line can come in more than one piece.
    createInterface({ input: child.stderr }).on("line", (line) => log.push(line));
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

// The browser of a bot ends just after the server, and writes until then. The retries of rmSync do not delete a file that
// came after its first look.
async function remove(folder) {
  for (let left = 40; ; left -= 1) {
    try { return rmSync(folder, { recursive: true, force: true }); } catch (error) { if (!left) throw error; }
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
}

export async function test(name, body, more) {
  const server = await serve(more);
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
    const line = error.stack.match(/[\w.]+\.mjs:\d+(?=:\d+\)?$)/m)?.[0];
    // The page asks for these again and again, so they would push out what the test did.
    const log = server.log.filter((entry) => !/^(view|computer|bot_files|list_\w+) ok/.test(entry)).slice(-8);
    results.push(["FAIL", name, `${line}: ${error.message.split("\n").slice(0, 40).join(" | ")} | server: ${log.join(" | ")}`]);
  } finally {
    await context.close();
    server.child.kill();
    await remove(server.data);
  }
}

export async function open(page, server) {
  await page.goto(server.page);
  await page.waitForSelector("text=Welcome to Crewdy");
}

export async function addBot(page, name) {
  await page.click("text=Add your first bot");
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

export async function ask(page, text) {
  await page.fill("#prompt", text);
  await page.press("#prompt", "Enter");
  await page.waitForSelector(`.bubble.you >> text=${text}`);
}

// Sends many commands at once on one socket and returns the replies in order.
export function calls(server, requests) {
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

// Runs one command, and gives its result or throws its error.
export async function call(server, cmd, args = {}) {
  const [reply] = await calls(server, [[cmd, args]]);
  if (reply.error) throw new Error(reply.error);
  return reply.ok;
}

// Asks again until the answer passes, because a bot works on its own thread.
export async function until(read, passes) {
  for (let tries = 0; ; tries += 1) {
    const value = await read();
    if (passes(value)) return value;
    // A browser of a bot can need some seconds to start on a computer that is busy.
    if (tries === 400) throw new Error(`still ${JSON.stringify(value).slice(0, 300)}`);
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
}

export const crew = (server, ...names) => names.reduce(
  async (ids, name) => [...await ids, await call(server, "add_bot", { name, harness: "stub" })], Promise.resolve([]));

export const turns = (server, chat) => call(server, "history_page", { chat });

export const ended = (list) => list.length > 0 && list.every((turn) => ["done", "failed", "interrupted", "note"].includes(turn.status));

export const tool = (name, input) => `tool ${name} ${JSON.stringify(input)}`;

export const tab = (page, name) => page.click(`#profile [data-key="tab-${name}"]`);

// Sends a prompt and waits for the end of its turn.
export async function say(server, bot, text) {
  const before = (await turns(server, bot)).length;
  await call(server, "send_prompt", { bot, text });
  return (await until(() => turns(server, bot), (list) => list.length > before && ended(list))).at(-1);
}

export const allow = async (server, decision = "once") => {
  const { approvals: [approval] } = await until(() => call(server, "view"), (view) => view.approvals.length === 1);
  await call(server, "decide_approval", { id: approval.id, decision });
  return approval;
};

// Starts a call of a tool and waits for the end of the turn, with the person's answer in between.
export async function act(server, bot, name, input, decision) {
  const count = (await turns(server, bot)).length;
  await call(server, "send_prompt", { bot, text: tool(name, input) });
  const approval = decision ? await allow(server, decision) : null;
  const list = await until(() => turns(server, bot), (list) => list.length > count && ended(list));
  return { approval, turn: list.at(-1) };
}

// The next tests use the page as a person does. The bots come from the core, because only the first one needs its sheet.
export async function openCrew(page, server, ...names) {
  await open(page, server);
  const ids = await crew(server, ...names);
  await page.waitForFunction((count) => document.querySelectorAll("nav [data-bot]").length === count, names.length);
  return ids;
}

export const typed = async (page, text) => { await page.fill("#prompt", text); await page.press("#prompt", "Enter"); };

export async function finish() {
  await browser.close();
  for (const [status, name, why] of results) console.log(`${status}  ${name}${why ? `: ${why}` : ""}`);
  const failed = results.filter(([status]) => status === "FAIL").length;
  console.log(`server ${engine}: ${results.length - failed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
}
