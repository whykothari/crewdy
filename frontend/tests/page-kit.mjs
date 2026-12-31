// The helpers of the page tests: the Crewdy page in a real browser with a fake Tauri bridge.
import { createRequire } from "node:module";
import { readFileSync, readdirSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";
import assert from "node:assert/strict";

// scripts/test-ui.sh puts the npx copy of Playwright on NODE_PATH, which only require reads.
const require = createRequire(import.meta.url);
const playwright = require("playwright");
const here = path.dirname(fileURLToPath(import.meta.url));
export const root = path.resolve(here, "../..");
const pages = pathToFileURL(path.join(root, "frontend/src/")).href;
// mock.js comes first. Each other mock-*.js adds the commands of one part of the window.
export const mock = ["mock.js", ...readdirSync(here).filter((name) => /^mock-.+\.js$/.test(name)).sort()]
  .map((name) => readFileSync(path.join(here, name), "utf8")).join("\n");
const shots = process.env.SHOTS;
export const engine = process.argv[3];
export const shot = (page, name) => shots && page.screenshot({ path: path.join(shots, `${engine}-${name}.png`), animations: "disabled" });

export const browser = await playwright[engine].launch();
// The page picks its keys from the name of the browser. WebKit calls itself a Mac on Linux too.
const probe = await browser.newPage();
export const mac = await probe.evaluate(() => navigator.userAgent.includes("Mac"));
export const mod = mac ? "Meta" : "Control";
await probe.close();
const results = [];

export async function open(size = { width: 1180, height: 720 }, scheme = "light", address = "index.html", ready = "#assistants button") {
  const context = await browser.newContext({ viewport: size, colorScheme: scheme });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(String(error)));
  page.on("console", (message) => { if (message.type() === "error") errors.push(message.text()); });
  await page.addInitScript(mock);
  await page.goto(pages + address);
  await page.waitForSelector(ready);
  return { context, page, errors };
}

export const width = (page, selector) => page.$eval(selector, (node) => Math.round(node.getBoundingClientRect().width));
export const title = (page) => page.$eval("#title", (node) => node.textContent);
export const edge = async (page, id) => {
  const box = await page.locator(`#${id}`).boundingBox();
  return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
};
export async function drag(page, id, toX) {
  const from = await edge(page, id);
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move(toX, from.y, { steps: 12 });
  await page.mouse.up();
}

export async function test(name, body) {
  const session = await open(...(body.size ? [body.size, body.scheme, body.address, body.ready] : []));
  try {
    await body(session.page);
    assert.deepEqual(session.errors, [], "page errors");
    results.push(["pass", name]);
  } catch (error) {
    results.push(["FAIL", name, error.message.split("\n").slice(0, 4).join(" | ")]);
  } finally {
    await session.context.close();
  }
}

export const dark = async (page) => {
  const background = await page.$eval("body", (node) => getComputedStyle(node).backgroundColor);
  assert.equal(background, "rgb(20, 20, 20)");
  await shot(page, "dark");
};

export const inside = async (page, selector) => {
  const box = await page.locator(selector).boundingBox();
  assert.ok(box.y + box.height <= page.viewportSize().height, `${selector} ends at ${Math.round(box.y + box.height)} px`);
};

export const small = async (page) => {
  assert.ok(await width(page, ".chat") >= 360, `chat is ${await width(page, ".chat")} px`);
  await inside(page, "#composer");
  await inside(page, ".status");
  await inside(page, ".details");
  await shot(page, "small");
};

export const ask = (page, text) => page.fill("#prompt", text).then(() => page.press("#prompt", "Enter"));

export const invoked = (page, name) => page.evaluate((cmd) => calls.filter(([c]) => c === cmd).map(([, args]) => args), name);

export const tab = (page, name) => page.click(`#profile [data-key="tab-${name}"]`);

export const focused = (page) => page.evaluate(() => { const { id, dataset, textContent } = document.activeElement; return id || dataset.key || textContent; });

export const openPane = async (page, name) => {
  await page.keyboard.press(`${mod}+Comma`);
  await page.click(`#settings-nav >> text=${name}`);
};

export async function finish() {
  await browser.close();
  for (const [status, name, why] of results) console.log(`${status}  ${name}${why ? `: ${why}` : ""}`);
  const failed = results.filter(([status]) => status === "FAIL").length;
  console.log(`${engine}: ${results.length - failed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
}
