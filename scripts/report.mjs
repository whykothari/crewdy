// Writes the test report page from the files that scripts/test-all.sh leaves in the report folder.
// Run: node scripts/report.mjs target/test-report
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { execSync } from "node:child_process";
import path from "node:path";

const folder = process.argv[2] ?? "target/test-report";
const escape = (text) => String(text).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
const git = (args) => { try { return execSync(`git ${args}`, { encoding: "utf8" }).trim(); } catch { return "unknown"; } };

// Counts the tests in a log: cargo prints "test result: ok. 16 passed; 0 failed", our page tests print "5 passed, 0 failed".
function counts(log) {
  let passed = 0, failed = 0;
  for (const match of log.matchAll(/(\d+) passed[;,] (\d+) failed/g)) {
    passed += Number(match[1]);
    failed += Number(match[2]);
  }
  return { passed, failed };
}

const layers = readFileSync(path.join(folder, "layers.tsv"), "utf8").trim().split("\n").map((line) => {
  const [id, name, code, seconds] = line.split("\t");
  const log = readFileSync(path.join(folder, "logs", `${id}.log`), "utf8");
  const lines = log.trim().split("\n");
  return {
    id, name, ok: code === "0", seconds: Number(seconds), ...counts(log),
    failures: lines.filter((l) => /^FAIL|^error|panicked|FAILED/.test(l)).slice(0, 20),
    tail: lines.slice(-25).join("\n"),
  };
});
// The images go inside the page, so the one file is the whole proof and can be sent alone.
const image = (file) => `data:image/png;base64,${readFileSync(path.join(folder, "shots", file)).toString("base64")}`;
const shots = readdirSync(path.join(folder, "shots")).filter((f) => f.endsWith(".png")).sort();
const passed = layers.filter((l) => l.ok).length;
const tests = layers.reduce((sum, l) => sum + l.passed, 0);
const failedTests = layers.reduce((sum, l) => sum + l.failed, 0);
const seconds = layers.reduce((sum, l) => sum + l.seconds, 0);
const allOk = passed === layers.length;

const card = (l) => `
<section class="layer ${l.ok ? "ok" : "bad"}">
  <h2>${l.ok ? "Pass" : "Fail"}: ${escape(l.name)}</h2>
  <p class="meta">${l.passed || l.failed ? `${l.passed} passed, ${l.failed} failed. ` : ""}${l.seconds} s. Log: <a href="logs/${l.id}.log">logs/${l.id}.log</a></p>
  ${l.failures.length ? `<pre class="fail">${escape(l.failures.join("\n"))}</pre>` : ""}
  <details><summary>Last lines of the log</summary><pre>${escape(l.tail)}</pre></details>
</section>`;

const page = `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Crewdy test report</title>
<style>
:root { --bg: #fff; --fg: #1d1d1f; --muted: #6e6e73; --ok: #e7f6ec; --ok-ink: #1b5e33; --bad: #fdecea; --bad-ink: #8a1c13; --line: #d2d2d7; }
@media (prefers-color-scheme: dark) { :root { --bg: #1c1c1e; --fg: #f5f5f7; --muted: #a1a1a6; --ok: #10301c; --ok-ink: #a8e6bd; --bad: #3b1210; --bad-ink: #f5b5ae; --line: #3a3a3c; } }
body { margin: 0; padding: 24px 16px; background: var(--bg); color: var(--fg); font: 15px/1.5 -apple-system, system-ui, sans-serif; }
main { max-width: 980px; margin: 0 auto; }
h1 { font-size: 26px; margin: 0 0 4px; } h2 { font-size: 17px; margin: 0 0 4px; }
.meta { color: var(--muted); margin: 0 0 8px; }
.summary { padding: 16px; border-radius: 12px; margin: 16px 0; background: ${allOk ? "var(--ok)" : "var(--bad)"}; color: ${allOk ? "var(--ok-ink)" : "var(--bad-ink)"}; font-size: 18px; }
.layer { border: 1px solid var(--line); border-left: 6px solid; border-radius: 10px; padding: 14px 16px; margin: 10px 0; }
.layer.ok { border-left-color: #34a853; } .layer.bad { border-left-color: #d93025; }
pre { overflow-x: auto; font-size: 12px; background: rgba(127,127,127,.12); padding: 10px; border-radius: 8px; white-space: pre-wrap; }
pre.fail { color: var(--bad-ink); background: var(--bad); }
.shots { display: grid; grid-template-columns: repeat(auto-fill, minmax(280px, 1fr)); gap: 12px; }
figure { margin: 0; } figure img { width: 100%; border: 1px solid var(--line); border-radius: 8px; } figcaption { color: var(--muted); font-size: 13px; }
a { color: inherit; }
</style></head><body><main>
<h1>Crewdy test report</h1>
<p class="meta">${escape(new Date().toLocaleString())}. Commit ${escape(git("rev-parse --short HEAD"))}${git("status --porcelain") ? " with changes not committed" : ""}.</p>
<div class="summary">${allOk ? "All layers pass" : `${layers.length - passed} of ${layers.length} layers fail`}: ${tests} tests passed, ${failedTests} failed, in ${seconds} s.</div>
${layers.map(card).join("")}
<h2 style="margin-top:24px">Screenshots</h2>
<div class="shots">${shots.map((f) => `<figure><img src="${image(f)}" alt="${escape(f)}"><figcaption>${escape(f)}</figcaption></figure>`).join("") || "<p class=meta>No screenshots.</p>"}</div>
<p class="meta" style="margin-top:24px">Not in this report yet: speech tests (later), and the native app check with XCUITest.</p>
</main></body></html>`;

writeFileSync(path.join(folder, "index.html"), page);
