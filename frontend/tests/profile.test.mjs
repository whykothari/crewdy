// Profiles the Crewdy page with the Chrome DevTools Protocol, and checks speed and memory budgets.
// Run: ./scripts/test-ui.sh. Set SHOTS to a folder to keep the trace and CPU profile for the DevTools Performance panel.
import { createRequire } from "node:module";
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";
import assert from "node:assert/strict";

// scripts/test-ui.sh puts the npx copy of Playwright on NODE_PATH, which only require reads.
const require = createRequire(import.meta.url);
const { chromium } = require("playwright");
const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "../..");
const pageUrl = pathToFileURL(path.join(root, "frontend/src/index.html")).href;
const appJs = pathToFileURL(path.join(root, "frontend/src/app.js")).href;
// The same fakes as in page-kit.mjs.
const mock = ["mock.js", ...readdirSync(here).filter((name) => /^mock-.+\.js$/.test(name)).sort()]
  .map((name) => readFileSync(path.join(here, name), "utf8")).join("\n");
const out = process.env.SHOTS;
// A 4 times slower CPU stands in for an older laptop.
const SLOW_CPU = 4;
const LONG_TASK_MS = 50;
const DRAG_RUNS = 3;

const browser = await chromium.launch();
const results = [];
const report = [];

async function open({ clock = false } = {}) {
  const context = await browser.newContext({ viewport: { width: 1180, height: 720 } });
  const page = await context.newPage();
  if (clock) await page.clock.install();
  await page.addInitScript(mock);
  await page.goto(pageUrl);
  await page.waitForSelector("#assistants button");
  const cdp = await context.newCDPSession(page);
  await cdp.send("Performance.enable");
  return { context, page, cdp };
}

async function metrics(cdp) {
  const { metrics: list } = await cdp.send("Performance.getMetrics");
  return Object.fromEntries(list.map(({ name, value }) => [name, value]));
}

function delta(before, after, names) {
  return Object.fromEntries(names.map((name) => [name, +(after[name] - before[name]).toFixed(4)]));
}

async function trace(cdp, file, body) {
  const events = [];
  cdp.on("Tracing.dataCollected", ({ value }) => events.push(...value));
  const done = new Promise((resolve) => cdp.once("Tracing.tracingComplete", resolve));
  await cdp.send("Tracing.start", { categories: "devtools.timeline,disabled-by-default-devtools.timeline,v8.execute", transferMode: "ReportEvents" });
  await body();
  await cdp.send("Tracing.end");
  await done;
  if (out) writeFileSync(path.join(out, file), JSON.stringify({ traceEvents: events }));
  return events;
}

// Counts only the long tasks of the page's main thread: the renderer thread that got the pointer events.
// Long tasks of the browser, GPU, and IO threads are not page work, and a busy machine makes them often.
function longTasks(events) {
  const mains = new Set(events
    .filter((event) => event.ph === "M" && event.name === "thread_name" && event.args?.name === "CrRendererMain")
    .map((event) => `${event.pid}:${event.tid}`));
  const page = new Set(events
    .filter((event) => event.name === "EventDispatch" && event.args?.data?.type === "pointermove")
    .map((event) => `${event.pid}:${event.tid}`)
    .filter((thread) => mains.has(thread)));
  // Without the page thread, the test would see no long tasks and pass for no reason.
  if (page.size !== 1) throw new Error(`the trace has ${page.size} page threads, not 1`);
  return events
    .filter((event) => event.name === "RunTask" && event.ph === "X" && page.has(`${event.pid}:${event.tid}`))
    .filter((event) => event.dur / 1000 > LONG_TASK_MS)
    .map((event) => Math.round(event.dur / 1000));
}

async function test(name, body) {
  try {
    await body();
    results.push(["pass", name]);
  } catch (error) {
    results.push(["FAIL", name, error.message.split("\n")[0]]);
  }
}

async function drag(page, id, xs) {
  const box = await page.locator(`#${id}`).boundingBox();
  const y = box.y + box.height / 2;
  await page.mouse.move(box.x + box.width / 2, y);
  await page.mouse.down();
  for (const x of xs) await page.mouse.move(x, y);
  await page.mouse.up();
}

// A group with a task and a page, for the screens that show more than one bot.
const fill = (page) => page.evaluate(() => {
  const chat = mockChat({ name: "Trip", bots: ["NOVA", "GROK"] });
  mockTask({ title: "Book the hotel", chat, state: "needs_input", message: "Which one?" });
  mockPage({ title: "Packing list", body: "# Bags" });
});
const PLACES = { "a bot": "nav button:has-text('Nova')", "a group": "nav button:has-text('Trip')", Tasks: "#open-tasks", Pages: "#open-pages" };

for (const [place, button] of Object.entries(PLACES)) {
  await test(`the 3 s refresh does no layout and no style work on ${place} while nothing changes`, async () => {
    const { context, page, cdp } = await open({ clock: true });
    await fill(page);
    await page.click(button);
    await page.clock.runFor(3000);
    const views = () => page.evaluate(() => calls.filter(([cmd]) => cmd === "view").length);
    const firstViews = await views();
    // A slow computer can still draw the last change of the click.
    let before = await metrics(cdp);
    for (let last; last?.LayoutCount !== before.LayoutCount || last.RecalcStyleCount !== before.RecalcStyleCount;) {
      last = before;
      await new Promise((resolve) => setTimeout(resolve, 200));
      before = await metrics(cdp);
    }
    await page.clock.runFor(30000);
    const change = delta(before, await metrics(cdp), ["LayoutCount", "RecalcStyleCount", "ScriptDuration"]);
    report.push([`Idle on ${place}, 10 refreshes`, change]);
    assert.equal(await views() - firstViews, 10, "the refresh did not run 10 times");
    assert.equal(change.LayoutCount, 0, `layouts: ${change.LayoutCount}`);
    assert.equal(change.RecalcStyleCount, 0, `style passes: ${change.RecalcStyleCount}`);
    await context.close();
  });
}

await test(`a sidebar drag on a ${SLOW_CPU}x slower CPU has no task over ${LONG_TASK_MS} ms`, async () => {
  const xs = Array.from({ length: 80 }, (_, step) => 240 + 160 * Math.sin((step / 79) * Math.PI));
  // A slow drag in the page code is slow in every run. A pause of the machine comes in one run only, so the test
  // fails only when all the runs have a long task.
  const tries = [];
  for (let run = 0; run < DRAG_RUNS; run += 1) {
    const { context, page, cdp } = await open();
    // The first drag of a new page also compiles the drag code once. The budget is for each move after that.
    await drag(page, "sidebar-resizer", xs.slice(0, 5));
    await cdp.send("Emulation.setCPUThrottlingRate", { rate: SLOW_CPU });
    const before = await metrics(cdp);
    const events = await trace(cdp, "profile-drag.trace.json", () => drag(page, "sidebar-resizer", xs));
    const change = delta(before, await metrics(cdp), ["LayoutCount", "LayoutDuration", "RecalcStyleDuration", "ScriptDuration", "TaskDuration"]);
    await context.close();
    const slow = longTasks(events);
    tries.push(slow);
    if (!slow.length) {
      report.push(["Sidebar drag, 80 moves", { ...change, longTasks: 0, runs: run + 1 }]);
      break;
    }
  }
  assert.ok(tries.at(-1).length === 0, `long tasks (ms) in each of ${DRAG_RUNS} runs: ${tries.map((slow) => slow.join(", ")).join(" | ")}`);
});

await test(`switching pages 200 times keeps memory and DOM nodes flat`, async () => {
  const { context, page, cdp } = await open();
  await fill(page);
  await cdp.send("HeapProfiler.enable");
  // One collection can leave the last page behind, because a task still holds it. A real leak stays after all three.
  const settle = async () => {
    for (let run = 0; run < 3; run += 1) { await cdp.send("HeapProfiler.collectGarbage"); await page.waitForTimeout(50); }
    return metrics(cdp);
  };
  const visit = async (rounds) => { for (let round = 0; round < rounds; round += 1) for (const button of Object.values(PLACES)) await page.click(button); };
  await visit(5);
  const before = await settle();
  await cdp.send("Profiler.enable");
  await cdp.send("Profiler.start");
  await visit(50);
  const { profile } = await cdp.send("Profiler.stop");
  if (out) writeFileSync(path.join(out, "profile-switch.cpuprofile"), JSON.stringify(profile));
  const after = await settle();
  const heapKb = Math.round((after.JSHeapUsedSize - before.JSHeapUsedSize) / 1024);
  const nodes = after.Nodes - before.Nodes;
  const listeners = after.JSEventListeners - before.JSEventListeners;
  report.push(["Page switch, 200 times", { heapKb, nodes, listeners }]);
  assert.ok(heapKb < 512, `heap grew ${heapKb} KB`);
  assert.ok(nodes <= 0, `DOM grew ${nodes} nodes`);
  assert.ok(listeners <= 0, `listeners grew ${listeners}`);

  const ticks = new Map();
  const interval = (profile.endTime - profile.startTime) / profile.samples.length / 1000;
  const byId = new Map(profile.nodes.map((node) => [node.id, node]));
  for (const id of profile.samples) {
    const { callFrame } = byId.get(id);
    if (callFrame.url !== appJs) continue;
    const name = callFrame.functionName || "(top level)";
    ticks.set(name, (ticks.get(name) ?? 0) + interval);
  }
  const top = [...ticks].sort((a, b) => b[1] - a[1]).slice(0, 5).map(([name, ms]) => `${name} ${ms.toFixed(1)} ms`);
  report.push(["Top app.js functions, self time", top.join(", ") || "none sampled"]);
  await context.close();
});

await browser.close();
for (const [name, value] of report) console.log(`${name}: ${typeof value === "string" ? value : JSON.stringify(value)}`);
for (const [status, name, why] of results) console.log(`${status}  ${name}${why ? `: ${why}` : ""}`);
const failed = results.filter(([status]) => status === "FAIL").length;
console.log(`profile: ${results.length - failed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);
