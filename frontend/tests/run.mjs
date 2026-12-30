// Runs the tests of the window. Set SHOTS to a folder to keep screenshots. Run: ./scripts/test-ui.sh, or one part alone:
//   node run.mjs page <chromium|webkit> [part...]     the page with a fake bridge: app.test.mjs, <part>.page.mjs
//   node run.mjs server <chromium|webkit> [part...]   the page with the real core: server.test.mjs, <part>.server.mjs
import { readdirSync } from "node:fs";

const [kind, engine, ...parts] = process.argv.slice(2);
const main = { page: "app.test.mjs", server: "server.test.mjs" }[kind];
if (!main || !["chromium", "webkit"].includes(engine)) throw new Error("Usage: node run.mjs <page|server> <chromium|webkit> [part...]");
const files = [main, ...readdirSync(new URL(".", import.meta.url)).filter((name) => name.endsWith(`.${kind}.mjs`)).sort()];
const wanted = files.filter((name) => !parts.length || parts.includes(name.split(".")[0]));
if (!wanted.length) throw new Error(`No such part. The parts are: ${files.map((name) => name.split(".")[0]).join(", ")}`);
for (const name of wanted) await import(`./${name}`);
await (await import(`./${kind}-kit.mjs`)).finish();
