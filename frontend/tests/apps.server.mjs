// The apps, the outside agents, and Your setup in the window, against the real core.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";
import assert from "node:assert/strict";
import { serveNotes } from "./notes-app.mjs";
import { call, openCrew, shot, test, tool, typed, until } from "./server-kit.mjs";

const NOTES = fileURLToPath(new URL("./notes-app.mjs", import.meta.url));
const openPane = async (page, name) => {
  await page.keyboard.press(process.platform === "darwin" ? "Meta+Comma" : "Control+Comma");
  await page.click(`#settings-nav button:text-is('${name}')`);
};
const addApp = async (page, place, keys = "") => {
  await openPane(page, "Apps");
  await page.click("#settings >> text=Connect Apps");
  await page.click("#apps >> text=Add an app…");
  await page.fill("[data-key=name]", "Notes");
  await page.fill("[data-key=place]", place);
  await page.fill("[data-key=keys]", keys);
  await page.press("[data-key=place]", "Enter");
};
const closeAll = async (page) => { await page.click("#apps-close"); await page.keyboard.press("Escape"); await page.waitForSelector("#settings", { state: "hidden" }); };
const status = (page, text) => page.waitForFunction((want) => document.getElementById("apps-status").textContent.includes(want), text);

await test("a person signs in to a web app in the window, and a bot asks before it uses the app", async ({ page, server }) => {
  const notes = await serveNotes({ signIn: true });
  try {
    const [nova] = await openCrew(page, server, "Nova");
    await addApp(page, notes.url);
    await page.click("[data-key=sign-in]");
    await page.waitForSelector("text=Finish the sign-in in your browser");
    const signs = () => server.log.filter((line) => line.startsWith("open: http")).map((line) => line.slice("open: ".length));
    const [first] = await until(signs, (all) => all.length === 1);
    // After Cancel, a late answer of the browser connects nothing.
    await page.click("#apps >> text=Cancel");
    await page.waitForSelector("text=Sign in to Notes");
    assert.match(await (await fetch(first)).text(), /This sign-in is too old/);
    await page.click("[data-key=sign-in]");
    const [, second] = await until(signs, (all) => all.length === 2);
    await fetch(second);
    await status(page, "Notes is connected. Now choose the bots that can use it.");
    await page.check(`[data-key='bot-${nova}']`);
    await page.selectOption("[data-key=class-list_notes]", "read");
    await status(page, "runs with no question now");
    await shot(page, "apps-app");
    await closeAll(page);
    await typed(page, tool("notes__list_notes", {}));
    await page.waitForSelector(".call-name >> text=Notes: list notes");
    await page.waitForSelector(".reply >> text=Buy milk");
    await typed(page, tool("notes__add_note", { text: "Tea" }));
    await page.waitForSelector(".approval >> text=Notes: add note");
    await shot(page, "apps-approval");
    assert.deepEqual(notes.app.notes, ["Buy milk"]);
    await page.click(".approval >> text=Always allow this");
    await page.waitForSelector(".reply >> text=Tea");
    assert.deepEqual(notes.app.notes, ["Buy milk", "Tea"]);
    await openPane(page, "Apps");
    await page.click("#settings .app-row:has-text('Notes')");
    await page.click("#apps >> text=Remove…");
    await page.click("#confirm-ok");
    await status(page, "Notes is removed.");
    assert.deepEqual((await call(server, "list_apps")).connected, []);
  } finally { notes.close(); }
});

await test("a program starts only after its key and a yes in the window", async ({ page, server }) => {
  await openCrew(page, server, "Nova");
  await addApp(page, `node '${NOTES}'`, "NOTES_KEY");
  await page.fill("[data-key=key-NOTES_KEY]", "12345");
  await page.press("[data-key=key-NOTES_KEY]", "Enter");
  await page.waitForSelector("text=Can Notes run on this computer?");
  assert.equal((await call(server, "list_apps")).connected[0].state, "approve");
  await shot(page, "apps-approve");
  await page.click("#apps >> text=Allow and start");
  await status(page, "Notes is connected.");
  await page.waitForSelector(".app-tool >> text=List notes");
});

await test("a person adds an app source, an outside agent, and a skill of the setup in the window", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  const write = (file, value) => {
    mkdirSync(path.dirname(path.join(server.data, file)), { recursive: true });
    writeFileSync(path.join(server.data, file), typeof value === "string" ? value : JSON.stringify(value));
  };
  write("my-apps/apps/notes/plugin.json", { $schema: "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json", name: "notes", description: "Keeps notes.", extensions: { "com.whykothari.crewdy": { app: "./card.json" } } });
  write("my-apps/apps/notes/card.json", { displayName: "Notes", categories: ["Productivity"], prompts: ["List my notes"] });
  write("my-apps/apps/notes/mcp.json", { mcpServers: { notes: { type: "stdio", command: "node", args: ["app.mjs"] } } });
  write("my-apps/apps/notes/app.mjs", readFileSync(NOTES, "utf8"));
  write("home/.claude/skills/trip/SKILL.md", "---\ndescription: Plans a trip\n---\nPlan the trip");
  await openPane(page, "Apps");
  await page.click("[data-key=add-source]");
  await page.fill("[data-key=source]", path.join(server.data, "my-apps"));
  await page.press("[data-key=source]", "Enter");
  await status(page, "Crewdy found 1 app.");
  await page.click("#apps .app-row:has-text('Notes')");
  await page.waitForSelector("#apps >> text=node app.mjs");
  await page.click("[data-key=connect]");
  await page.click("#apps >> text=Allow and start");
  await status(page, "Notes is connected.");
  await page.click("#apps-close");

  await page.click("#settings-nav button:text-is('Outside agents')");
  await page.click("[data-key=add-outside]");
  await page.fill("[data-key=outside-name]", "Codex");
  assert.deepEqual([await page.isChecked("[data-key=level-read]"), await page.isChecked(`[data-key='reach-${nova}']`)], [true, false]);
  await page.check("[data-key=level-ask]");
  await page.check(`[data-key='reach-${nova}']`);
  await page.click("[data-key=outside-save]");
  await page.waitForSelector("text=Codex is added");
  await page.click("[data-key=copy-codex]");
  await page.click("[data-key=outside-done]");
  assert.deepEqual((await call(server, "list_outside_agents")).map((agent) => [agent.name, agent.level, agent.bots, agent.on]), [["Codex", "ask", [nova], true]]);

  await page.click("#settings-nav button:text-is('Your setup')");
  await page.click("[data-key=kind-skill]");
  await page.check(".setup-item:has-text('trip') .switch");
  assert.deepEqual(await call(server, "list_skills"), []);
  await page.click(".setup-item:has-text('trip') .pick:has-text('Nova') input");
  await until(() => call(server, "list_skills"), (skills) => skills.some((skill) => skill.name === "trip" && skill.bots.includes(nova)));
  await page.click("#settings-nav button:text-is('Skills')");
  await page.waitForSelector("text=Open Your setup");
});
