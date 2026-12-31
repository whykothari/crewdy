// The page with a fake bridge. page-kit.mjs has the helpers, and run.mjs runs this file.
import assert from "node:assert/strict";
import { ask, browser, dark, drag, focused, inside, invoked, mac, mod, open, openPane, shot, small, tab, test, title, width } from "./page-kit.mjs";

await test("shows one sidebar row for each bot and opens the last page", async (page) => {
  assert.deepEqual(await page.$$eval("nav .name", (nodes) => nodes.map((node) => node.textContent)), ["Nova", "Grok"]);
  assert.equal(await title(page), "Nova");
  assert.equal(await page.textContent(".who h1"), "Nova");
  assert.match(await page.textContent("#messages"), /two meetings/);
  await shot(page, "start");
});

await test("a click on a bot opens its page and its own details", async (page) => {
  await page.click("nav button:has-text('Grok')");
  assert.equal(await title(page), "Grok");
  assert.equal(await page.textContent(".who h1"), "Grok");
  assert.deepEqual(await page.evaluate(() => calls.filter(([cmd]) => cmd === "open_page")), [["open_page", { bot: "GROK" }]]);
  assert.equal(await page.getAttribute("nav button:has-text('Grok')", "aria-current"), "page");
});

await test("back and forward move through the opened pages", async (page) => {
  assert.equal(await page.isDisabled("#back"), true);
  await page.click("nav button:has-text('Grok')");
  assert.equal(await page.isDisabled("#back"), false);
  await page.click("#back");
  assert.equal(await title(page), "Nova");
  assert.equal(await page.isDisabled("#forward"), false);
  await page.click("#forward");
  assert.equal(await title(page), "Grok");
  assert.equal(await page.isDisabled("#forward"), true);
});

await test("a wake word page change goes into the back history", async (page) => {
  await page.evaluate(() => mockWake("GROK"));
  await page.waitForFunction(() => document.getElementById("title").textContent.endsWith("Grok"));
  await page.click("#back");
  assert.equal(await title(page), "Nova");
});

await test("the sidebar resizes by mouse between 260 and 420 px", async (page) => {
  assert.equal(await width(page, ".sidebar"), 280);
  await drag(page, "sidebar-resizer", 330);
  assert.equal(await width(page, ".sidebar"), 330);
  await drag(page, "sidebar-resizer", 900);
  assert.equal(await width(page, ".sidebar"), 420);
  await drag(page, "sidebar-resizer", 200);
  assert.equal(await width(page, ".sidebar"), 260);
});

const railed = (page) => page.evaluate(() => document.body.classList.contains("sidebar-rail"));

await test("a drag under 140 px collapses the sidebar to an icon rail that never closes", async (page) => {
  await drag(page, "sidebar-resizer", 300);
  await drag(page, "sidebar-resizer", 0);
  assert.equal(await railed(page), true);
  assert.equal(await width(page, ".sidebar"), 64);
  assert.equal(await page.isVisible("#corner"), true);
  assert.equal(await page.isVisible("#status"), false);
  assert.equal(await page.$$eval("nav .avatar", (nodes) => nodes.filter((node) => node.offsetWidth === 32).length), 2);
  assert.equal(await page.$$eval("nav .text", (nodes) => nodes.every((node) => node.offsetWidth === 0)), true);
  assert.equal(await page.getAttribute("nav button:nth-child(2)", "aria-label"), "Grok");
  await page.click("nav button:nth-child(2)");
  assert.equal(await title(page), "Grok");
  await page.click("#sidebar-toggle");
  assert.equal(await width(page, ".sidebar"), 300);
  await page.click("#sidebar-toggle");
  await page.click("#sidebar-toggle");
  assert.equal(await railed(page), false);
});

await test("the corner menu works by keyboard and opens the Setup checklist", async (page) => {
  assert.equal(await page.isVisible("#corner-menu"), false);
  await page.click("#corner");
  assert.equal(await page.isVisible("#corner-menu"), true);
  assert.equal(await page.getAttribute("#corner", "aria-expanded"), "true");
  const [menu, button] = await Promise.all(["#corner-menu", "#corner"].map((s) => page.locator(s).boundingBox()));
  assert.ok(menu.y + menu.height <= button.y, "the menu opens above the button");
  const shown = () => page.$$eval("#corner-menu [role=menuitem]", (nodes) => nodes.filter((node) => !node.hidden).map((node) => node.textContent));
  assert.deepEqual(await shown(), ["Add bot…", "Support›", "Usage", "I am away", `Settings…${mac ? "⌘," : ""}`, `Quit Crewdy${mac ? "⌘Q" : ""}`]);
  await page.keyboard.press("ArrowDown");
  assert.equal(await page.evaluate(() => document.activeElement.id), "support-item");
  await page.keyboard.press("ArrowRight");
  assert.equal(await page.isVisible("#support-menu"), true);
  assert.deepEqual(await page.$$eval("#support-menu [role=menuitem]", (nodes) => nodes.map((node) => node.textContent)),
    ["Help center", `Keyboard shortcuts${mac ? "⌘/" : ""}`, "Setup checklist", "Report a problem…", "About Crewdy"]);
  const [support, item] = await Promise.all(["#support-menu", "#support-item"].map((s) => page.locator(s).boundingBox()));
  assert.ok(support.x >= item.x + item.width, "Support opens to the right");
  await page.keyboard.press("ArrowLeft");
  assert.equal(await page.isVisible("#support-menu"), false);
  assert.equal(await page.evaluate(() => document.activeElement.id), "support-item");
  await page.keyboard.press("Escape");
  assert.equal(await page.isVisible("#corner-menu"), false);
  assert.equal(await page.evaluate(() => document.activeElement.id), "corner");
  await page.click("#corner");
  await page.hover("#support-item");
  await page.click("#support-menu >> text=Setup checklist");
  await page.waitForSelector("#setup[open]");
  await page.click("#setup >> text=Done");
  await page.click("#corner");
  await page.mouse.click(700, 400);
  assert.equal(await page.isVisible("#corner-menu"), false);
});

const chosenAgent = (page) => page.$eval("#profile .agent input:checked", (node) => node.value);

await test("Add bot adds a bot on the chosen agent, opens its page, then opens Teach", async (page) => {
  await page.click("#corner");
  await page.click("text=Add bot…");
  await page.waitForSelector("#add-bot[open]");
  assert.equal(await page.evaluate(() => document.activeElement.id), "add-name");
  assert.deepEqual(await page.$$eval("#add-agents .agent-name", (n) => n.map((o) => o.textContent)), ["Claude Code", "Codex", "Antigravity"]);
  await shot(page, "add-bot");
  const ideas = await page.$$eval("#add-ideas .idea:not(.more)", (n) => n.map((x) => x.textContent));
  assert.equal(ideas.length, 4);
  assert.ok(ideas.every((name) => !/^(No|Gr)/.test(name)), `ideas start like a bot name: ${ideas}`);
  await page.click(`#add-ideas .idea:has-text('${ideas[0]}')`);
  assert.equal(await page.inputValue("#add-name"), ideas[0]);
  await page.fill("#add-name", "Rex");
  await page.click("#add-agents .agent:has-text('Codex')");
  await page.click("#add-submit");
  await page.waitForSelector("#teach[open]");
  assert.equal(await page.isVisible("#add-bot"), false);
  assert.equal(await page.textContent("#teach-title"), "Teach “Rex”");
  assert.deepEqual(await page.evaluate(() => calls.find(([cmd]) => cmd === "add_bot")[1]), { name: "Rex", harness: "codex" });
  assert.equal(await title(page), "Rex");
  assert.deepEqual(await page.$$eval("nav .name", (nodes) => nodes.map((node) => node.textContent)), ["Nova", "Grok", "Rex"]);
  await page.click("#teach-start");
  await page.waitForFunction(() => document.getElementById("teach-start").textContent === "Done");
  await page.click("#teach-start");
  assert.equal(await chosenAgent(page), "codex");
  assert.match(await page.textContent(".card.wake"), /Taught/);
});

await test("Add bot shows a name error under the field and keeps the sheet open", async (page) => {
  await page.click("#side-add");
  await page.click("#bot-menu >> text=New bot…");
  await page.waitForSelector("#add-bot[open]");
  assert.equal(await page.isVisible("#add-error"), false);
  await page.click("#add-submit");
  assert.equal(await page.textContent("#add-error"), "Type a name for the bot");
  assert.equal(await page.getAttribute("#add-name", "aria-invalid"), "true");
  await page.fill("#add-name", "nova");
  await page.press("#add-name", "Enter");
  await page.waitForFunction(() => /A bot named nova exists/.test(document.getElementById("add-error").textContent));
  await page.fill("#add-name", "R2");
  assert.equal(await page.isVisible("#add-error"), false, "typing clears the error");
  await page.click("#add-submit");
  await page.waitForFunction(() => /2 to 20 English letters/.test(document.getElementById("add-error").textContent));
  assert.equal(await page.isVisible("#add-bot"), true);
  assert.equal(await page.isVisible("#teach"), false);
  await page.click("#add-cancel");
  assert.equal(await page.isVisible("#add-bot"), false);
  assert.equal(await page.locator("nav .row").count(), 2);
});

await test("the line at the foot shows what Crewdy hears, then what needs the person, then what works", async (page) => {
  const line = (text) => page.evaluate((words) => { mockState().lines[0] = words; mockEmit("changed"); }, text);
  await ask(page, "Tidy the folder");
  await page.waitForSelector(".reply.waiting");
  await line("Nova is working");
  await page.evaluate(() => mockAsk("NOVA", "touch notes.txt"));
  await page.waitForFunction(() => document.getElementById("status").textContent === "Nova needs you");
  for (const heard of ["Listening for Grok", "The microphone is not there"]) {
    await line(heard);
    await page.waitForFunction((words) => document.getElementById("status").textContent === words, heard);
  }
  await line("Nova asks: run a command");
  await page.waitForFunction(() => document.getElementById("status").textContent === "Nova needs you");
});

await test("a toast stays in view above an open sheet", async (page) => {
  await page.keyboard.press("ControlOrMeta+,");
  await page.waitForSelector("#settings[open]");
  await page.evaluate(() => toast("Copied"));
  assert.ok(await page.evaluate(() => document.getElementById("toast").matches(":popover-open")), "it is in the top layer");
  assert.ok((await page.locator("#toast").boundingBox()).y < 20);
  await shot(page, "toast-sheet");
  await page.waitForFunction(() => document.getElementById("toast").hidden);
  for (const text of ["Copied again", "And again"]) await page.evaluate((words) => toast(words), text);
  assert.equal(await page.textContent("#toast"), "And again");
  assert.ok(await page.isVisible("#toast"));
  await page.waitForFunction(() => document.getElementById("toast").hidden);
});

await test("the details panel lists the agents with their state, and a click changes the agent", async (page) => {
  assert.equal(await page.textContent("#profile .agent-now"), "Claude CodeReadyChange…");
  await page.click("[data-key=agent-change]");
  await page.click("#profile .agents >> text=Cancel");
  assert.equal(await page.evaluate(() => document.activeElement.dataset.key), "agent-change");
  await page.click("[data-key=agent-change]");
  assert.equal(await page.evaluate(() => document.activeElement.value), "claude");
  assert.deepEqual(await page.$$eval("#profile .agent", (n) => n.map((o) => o.textContent)), ["Claude CodeReady",
    "CodexSigned outRun codex login in a terminal, then check again.",
    "AntigravityNot installedInstall Antigravity from antigravity.google, then check again."]);
  assert.equal(await chosenAgent(page), "claude");
  await page.click("#profile .agent:has-text('Codex')");
  await page.waitForFunction(() => calls.some(([cmd]) => cmd === "set_harness"));
  assert.deepEqual(await page.evaluate(() => calls.find(([cmd]) => cmd === "set_harness")[1]), { bot: "NOVA", harness: "codex" });
  await page.evaluate(() => mockEmit("changed"));
  await page.waitForTimeout(100);
  assert.equal(await chosenAgent(page), "codex");
  await page.evaluate(() => Object.assign(mockState().harnesses[1], { status: "ready", fix: "" }));
  await page.click("#profile >> text=Check again");
  await page.waitForFunction(() => document.querySelector("#profile .agent-now")?.textContent === "CodexReadyChange…");
  await page.keyboard.press(`${mod}+k`);
  await page.keyboard.type("nova");
  assert.equal(await page.textContent("#palette-list li[aria-selected=true] .hint"), "Codex");
});

await test("Add bot picks the first agent that is ready", async (page) => {
  await page.evaluate(() => { const [claude, codex] = mockState().harnesses; claude.status = "missing"; codex.status = "ready"; });
  await page.click("#side-add");
  await page.click("#bot-menu >> text=New bot…");
  await page.waitForFunction(() => document.querySelector("#add-agents input:checked")?.value === "codex");
});

await test("a bot from an old Crewdy shows that it has no agent, beside the agents to choose", async (page) => {
  await page.evaluate(() => { Object.assign(mockState().bots[0], { harness: "stub", harness_name: "No agent yet" }); mockEmit("changed"); });
  await page.waitForFunction(() => document.querySelector("#profile .agent").textContent.startsWith("No agent yet"));
  assert.equal(await chosenAgent(page), "stub");
  assert.equal(await page.locator("#profile .agent").count(), 4);
});

await test("Settings saves each change and Cmd+comma opens it", async (page) => {
  await page.keyboard.press(`${mod}+Comma`);
  await page.waitForSelector("#settings[open]");
  assert.equal(await page.textContent("#settings-title"), "General");
  await page.click("text=Open Crewdy at login");
  assert.equal((await page.evaluate(() => mockSettings())).launch_at_login, true);
  await page.click("#settings-nav >> text=Appearance");
  await page.click("[role=radio] >> text=Dark");
  assert.equal((await page.evaluate(() => mockSettings())).appearance, "dark");
  await page.click("#settings-nav >> text=Listening");
  await page.click("text=Listen for wake names");
  assert.equal((await page.evaluate(() => mockSettings())).listening, false);
  await page.click("#settings-nav >> text=Privacy");
  await page.click("text=Clear all chats");
  assert.equal(await page.evaluate(() => calls.some(([cmd]) => cmd === "clear_history")), false);
  await page.click("text=Click again to clear");
  await page.waitForFunction(() => document.getElementById("settings-status").textContent === "Chats cleared");
  assert.deepEqual(await page.$$eval("#settings-nav > *", (n) => n.map((b) => b.textContent)), ["General", "Appearance", "Desktop", "Phone", "", "Voice", "Listening", "Notices", "",
    "Skills", "Apps", "Your setup", "Outside agents", "Usage", "", "Access", "Approvals", "Rules", "Activity log", "Privacy"]);
  // The list names each pane that another file adds.
  assert.ok(await page.evaluate(() => Object.keys(PANES).every((name) => SECTIONS.flat().includes(name))));
  await page.click("#settings-done");
  assert.equal(await page.isVisible("#settings"), false);
});

await test("Keyboard shortcuts and About open from Support", async (page) => {
  await page.click("#corner");
  await page.hover("#support-item");
  await page.click("#support-menu >> text=Keyboard shortcuts");
  assert.deepEqual(await page.$$eval(".shortcut-column h3", (nodes) => nodes.map((node) => node.textContent)),
    ["Essentials", "Chat", "Voice", "Navigation", "Panels", "Window"]);
  assert.match(await page.textContent("#shortcut-list"), /Add bot/);
  await page.click("#shortcuts .close");
  await page.click("#corner");
  await page.hover("#support-item");
  await page.click("#support-menu >> text=About Crewdy");
  await page.waitForFunction(() => document.getElementById("about-version").textContent === "Version 0.2.0");
  assert.ok(await page.$eval(".about .lockup", (node) => node.complete && node.naturalWidth > 0));
});

await test("the details panel flags a name that cannot be a wake word", async (page) => {
  await page.evaluate(() => { mockState().bots[1].name_problem = "Use English letters and spaces only"; mockEmit("changed"); });
  await page.click("nav button:has-text('Grok')");
  await page.waitForFunction(() => document.querySelector(".who h1")?.textContent === "Grok");
  assert.match(await page.textContent(".card.wake"), /Rename the bot/);
  assert.equal(await page.textContent("[data-group=wake] .note"), "Use English letters and spaces only");
});

await test("the details panel shows status, agent, voice, and an Activity tab", async (page) => {
  assert.deepEqual(await page.$$eval(".tabs [role=tab]", (nodes) => nodes.map((node) => node.textContent)), ["Profile", "Memories", "Routines", "Activity"]);
  assert.match(await page.textContent(".status-card"), /Asleep/);
  assert.deepEqual(await page.$$eval("#profile .section", (n) => n.map((x) => x.textContent)), ["Status", "Agent"]);
  await page.click("[data-group=voice] summary");
  assert.equal(await page.inputValue("select[aria-label=Voice]"), "");
  await page.waitForFunction(() => document.querySelectorAll("select[aria-label=Voice] option").length === 3);
  await page.selectOption("select[aria-label=Voice]", "Samantha");
  await page.waitForFunction(() => document.querySelector("select[aria-label=Voice]").value === "Samantha");
  await page.selectOption("select[aria-label=Speed]", "1.2");
  const voice = await page.evaluate(() => calls.filter(([cmd]) => cmd === "set_voice").at(-1)[1]);
  assert.deepEqual(voice, { bot: "NOVA", voice: "Samantha", speed: 1.2 });
  assert.match(await page.textContent("#profile"), /LanguageEnglish/);
  await page.click(".tabs >> text=Activity");
  assert.deepEqual(await page.$$eval(".activity .said", (nodes) => nodes.map((node) => node.textContent)),
    ["What is on my calendar today", "What is the weather"]);
  await page.reload();
  await page.waitForSelector(".tabs");
  assert.equal(await page.textContent(".tabs [aria-selected=true]"), "Activity");
});

await test("Voice and Wake name collapse and keep their state", async (page) => {
  await page.click("nav button:has-text('Grok')");
  await page.waitForFunction(() => document.querySelector(".who h1")?.textContent === "Grok");
  assert.deepEqual(await page.$$eval(".group .group-title", (nodes) => nodes.map((node) => node.textContent)), ["Files", "Apps", "Rules", "Computer", "Access", "Voice", "Notices", "Ideas", "Wake name"]);
  assert.match(await page.textContent("[data-group=voice] summary"), /System voice, 1.0x/);
  assert.equal(await page.evaluate(() => document.querySelector("[data-group=voice]").open), false);
  assert.match(await page.textContent("[data-group=wake] summary"), /Not ready/);
  assert.equal(await page.evaluate(() => document.querySelector("[data-group=wake]").open), true);
  assert.match(await page.textContent(".card.wake"), /“.+”Not taught/);
  await page.click("[data-group=wake] summary");
  await page.waitForFunction(() => localStorage.getItem("group-wake") === "closed");
  assert.equal(await page.isVisible(".card.wake button"), false);
  await page.reload();
  await page.waitForSelector(".group");
  assert.equal(await page.evaluate(() => document.querySelector("[data-group=wake]").open), false);
});

await test("two messages that the person sends fast both go out, in their order", async (page) => {
  await page.evaluate(() => {
    const box = document.getElementById("prompt");
    for (const text of ["first", "second", "third"]) {
      box.value = text;
      box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    }
  });
  const sent = () => calls.filter(([cmd]) => cmd === "send_prompt").map(([, { text }]) => text);
  await page.waitForFunction(() => calls.filter(([cmd]) => cmd === "send_prompt").length === 3);
  assert.deepEqual(await page.evaluate(sent), ["first", "second", "third"]);
  assert.equal(await page.inputValue("#prompt"), "");
});

await test("a message that Crewdy refuses comes back in front of what the person types", async (page) => {
  await page.evaluate(() => {
    mockSkill({ name: "tidy", on: false });
    const box = document.getElementById("prompt");
    box.value = "/tidy";
    box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    box.value = "and then";
  });
  await page.waitForFunction(() => document.getElementById("prompt").value === "/tidy\nand then");
});

await test("a bot is asleep between prompts and working while a prompt waits", async (page) => {
  await page.waitForFunction(() => document.querySelector(".status-card")?.textContent.includes("Asleep"));
  assert.equal(await page.$$eval(".status-art .zz", (nodes) => nodes.length), 2);
  await page.evaluate(() => {
    window.mockState().history.NOVA.push({ time: 1762887600, prompt: "Book a table", answer: "", choices: [], answered: 0 });
    mockEmit("changed");
  });
  await page.waitForFunction(() => document.querySelector(".status-card")?.textContent.includes("Working"));
  assert.equal(await page.$$eval(".status-art.working", (nodes) => nodes.length), 1);
});

await test("a drag out of the rail opens the sidebar at the drag width", async (page) => {
  await page.click("#sidebar-toggle");
  assert.equal(await width(page, ".sidebar"), 64);
  await drag(page, "sidebar-resizer", 260);
  assert.equal(await railed(page), false);
  assert.equal(await width(page, ".sidebar"), 260);
});

await test("the details panel resizes by mouse and hides when dragged closed", async (page) => {
  assert.equal(await width(page, ".details"), 360);
  await drag(page, "details-resizer", 1180 - 450);
  assert.equal(await width(page, ".details"), 450);
  await drag(page, "details-resizer", 1150);
  assert.equal(await page.evaluate(() => document.body.classList.contains("no-details")), true);
  await page.click("#details-toggle");
  assert.equal(await width(page, ".details"), 450);
});

await test("the bot name at the top of the chat opens the details panel", async (page) => {
  await page.click("#details-toggle");
  assert.equal(await width(page, ".details"), 0);
  await page.click("#title");
  assert.equal(await width(page, ".details"), 360);
  await page.click("#title");
  assert.equal(await width(page, ".details"), 360);
});

await test("the chat keeps 360 px when both panels are wide", async (page) => {
  await drag(page, "sidebar-resizer", 900);
  await drag(page, "details-resizer", 0);
  assert.ok(await width(page, ".chat") >= 360, `chat is ${await width(page, ".chat")} px`);
});

await test("panel widths and hidden panels stay after a reload", async (page) => {
  await drag(page, "sidebar-resizer", 310);
  await page.click("#details-toggle");
  await page.reload();
  await page.waitForSelector("#assistants button");
  assert.equal(await width(page, ".sidebar"), 310);
  assert.equal(await page.evaluate(() => document.body.classList.contains("no-details")), true);
});

await test("double-click and arrow keys change the sidebar width", async (page) => {
  await page.focus("#sidebar-resizer");
  await page.keyboard.press("ArrowRight");
  assert.equal(await width(page, ".sidebar"), 296);
  await page.dblclick("#sidebar-resizer");
  assert.equal(await width(page, ".sidebar"), 280);
});

await test("keyboard shortcuts open bots, go back, and hide panels", async (page) => {
  await page.keyboard.press(`${mod}+2`);
  assert.equal(await title(page), "Grok");
  await page.keyboard.press(mac ? "Meta+BracketLeft" : "Alt+ArrowLeft");
  assert.equal(await title(page), "Nova");
  await page.keyboard.press(mac ? "Control+Meta+KeyS" : "F9");
  assert.equal(await railed(page), true);
  await page.keyboard.press(`Alt+${mod}+KeyI`);
  assert.equal(await page.evaluate(() => document.body.classList.contains("no-details")), true);
});

await test("the macOS menu bar commands reach the page", async (page) => {
  await page.evaluate(() => mockEmit("menu", "toggle-sidebar"));
  assert.equal(await railed(page), true);
  await page.evaluate(() => { mockWake("GROK"); });
  await page.waitForFunction(() => document.getElementById("title").textContent.endsWith("Grok"));
  await page.evaluate(() => mockEmit("menu", "back"));
  await page.waitForFunction(() => document.getElementById("title").textContent.endsWith("Nova"));
});

await test("top bar buttons show help tags with their shortcuts", async (page) => {
  assert.equal(await page.getAttribute("#back", "title"), mac ? "Back (⌘[)" : "Back (Alt+←)");
  assert.equal(await page.getAttribute("#sidebar-toggle", "title"), `Collapse or expand the sidebar (${mac ? "⌃⌘S" : "F9"})`);
});

await test("the browser menu shows only on message text", async (page) => {
  const blocked = (selector) => page.$eval(selector, (node) => !node.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true })));
  assert.equal(await blocked(".topbar"), true);
  assert.equal(await blocked("nav button"), true);
  assert.equal(await blocked(".bubble"), false);
});

await test("controls use the arrow cursor and the system font size", async (page) => {
  assert.equal(await page.$eval("nav button", (node) => getComputedStyle(node).cursor), "default");
  assert.equal(await page.$eval("body", (node) => getComputedStyle(node).fontSize), "13px");
  assert.equal(await page.$eval(".bubble", (node) => getComputedStyle(node).fontSize), "15px");
});

const sheetOpen = (page) => page.$eval("#teach", (node) => node.open);
const status = (page) => page.textContent("#teach-status");

await test("Teach wake name hears the name 5 times and marks it taught", async (page) => {
  await page.click("nav button:has-text('Grok')");
  assert.match(await page.textContent(".card.wake"), /Not taught/);
  await page.click(".card.wake button");
  assert.equal(await sheetOpen(page), true);
  assert.equal(await page.textContent("#teach-title"), "Teach “Grok”");
  await page.click("#teach-start");
  await page.waitForFunction(() => document.getElementById("teach-start").textContent === "Done");
  assert.equal(await page.$$eval(".takes li.done", (nodes) => nodes.length), 5);
  assert.match(await status(page), /Crewdy now wakes Grok/);
  await page.click("#teach-start");
  assert.equal(await sheetOpen(page), false);
  assert.match(await page.textContent(".card.wake"), /Taught/);
});

await test("after the first name the window asks for one sentence, and Skip keeps the name", async (page) => {
  await page.evaluate(() => { mockState().sentence = "The quick brown fox jumps over the lazy dog, and then the team reviews the plan for next week."; mockEmit("changed"); });
  await page.click('[data-bot="GROK"]');
  await page.click(".card.wake button");
  await page.click("#teach-start");
  await page.waitForSelector("#teach-sentence:not([hidden])");
  assert.equal(await page.textContent("#teach-title"), "Read one sentence");
  assert.match(await page.textContent("#teach-text"), /Crewdy now wakes Grok.*once for all bots/);
  assert.equal(await page.$$eval(".takes li", (nodes) => nodes.length), 1);
  await shot(page, "teach-sentence");
  await page.evaluate(() => { window.mockSentenceError = "Crewdy did not hear the sentence. Read it again after the tone."; });
  await page.click("#teach-start");
  await page.waitForFunction(() => document.getElementById("teach-start").textContent === "Try again");
  assert.match(await status(page), /did not hear the sentence/);
  await page.click("#teach-cancel");
  assert.equal(await sheetOpen(page), false);
  assert.ok(await page.evaluate(() => mockState().bots.find((bot) => bot.id === "GROK").has_word && mockState().sentence), "the name stays, and the sentence can come later");
});

await test("one sentence is enough for all bots", async (page) => {
  await page.evaluate(() => { mockState().sentence = "The quick brown fox."; mockEmit("changed"); });
  await page.click('[data-bot="GROK"]');
  await page.click(".card.wake button");
  await page.click("#teach-start");
  await page.waitForSelector("#teach-sentence:not([hidden])");
  await page.click("#teach-start");
  await page.waitForFunction(() => document.getElementById("teach-start").textContent === "Done");
  await page.click("#teach-start");
  await page.click('[data-group="wake"] summary');
  await page.click(".card.wake button");
  assert.equal(await page.isVisible("#teach-sentence"), false);
  await page.click("#teach-start");
  await page.waitForFunction(() => document.getElementById("teach-start").textContent === "Done");
  assert.equal(await page.$$eval(".takes li.done", (nodes) => nodes.length), 5);
});

async function teachTo(page, name) {
  await page.click("#teach-start");
  await page.waitForFunction(() => document.getElementById("teach-start").textContent === "Done");
  await page.click("#teach-start");
  await page.waitForFunction((name) => document.querySelector(".who h1")?.textContent === name, name);
}

await test("a rename saves only after the 5 takes", async (page) => {
  await page.click(".name-line .icon");
  await page.fill(".rename", "Atlas");
  await page.press(".rename", "Enter");
  assert.equal(await page.textContent("#teach-title"), "Rename to “Atlas”");
  assert.match(await page.textContent("#teach-text"), /the name stays “Nova”/);
  assert.equal(await title(page), "Nova");
  await teachTo(page, "Atlas");
  assert.equal(await title(page), "Atlas");
  assert.deepEqual(await page.$$eval("nav .name", (nodes) => nodes.map((node) => node.textContent)), ["Atlas", "Grok"]);
  assert.deepEqual(await page.evaluate(() => calls.find(([cmd]) => cmd === "teach_wake_name")[1]), { bot: "NOVA", name: "Atlas" });
});

await test("Escape ends a rename with no change", async (page) => {
  await page.click(".name-line .icon");
  await page.fill(".rename", "Atlas");
  await page.press(".rename", "Escape");
  assert.equal(await sheetOpen(page), false);
  assert.equal(await page.textContent(".who h1"), "Nova");
});

await test("Cancel stops the recording and keeps the old name", async (page) => {
  await page.evaluate(() => { window.mockTakeMs = 400; });
  await page.click(".name-line .icon");
  await page.fill(".rename", "Atlas");
  await page.press(".rename", "Enter");
  await page.click("#teach-start");
  await page.waitForFunction(() => document.getElementById("teach-status").textContent.startsWith("Say"));
  await page.click("#teach-cancel");
  assert.equal(await sheetOpen(page), false);
  assert.ok(await page.evaluate(() => calls.some(([cmd]) => cmd === "stop_teaching")));
  await page.waitForTimeout(600);
  assert.equal(await page.textContent(".who h1"), "Nova");
});

await test("a bad or unheard name shows why and offers Try again", async (page) => {
  for (const [name, why] of [["Nova2", /English letters/], ["Mumble", /could not hear/]]) {
    await page.click(".name-line .icon");
    await page.fill(".rename", name);
    await page.press(".rename", "Enter");
    await page.click("#teach-start");
    await page.waitForFunction(() => document.getElementById("teach-start").textContent === "Try again");
    assert.match(await status(page), why);
    await page.click("#teach-cancel");
    assert.equal(await page.textContent(".who h1"), "Nova");
  }
});

async function pickImage(page) {
  const png = await page.evaluate(() => {
    const canvas = Object.assign(document.createElement("canvas"), { width: 300, height: 200 });
    const context = canvas.getContext("2d");
    context.fillStyle = "#2f6f9f";
    context.fillRect(0, 0, 300, 200);
    return canvas.toDataURL("image/png").split(",")[1];
  });
  await page.click(".photo");
  await page.click("#avatar-editor [role=tab] >> text=Photo");
  const [chooser] = await Promise.all([page.waitForEvent("filechooser"), page.click("text=Choose image…")]);
  await chooser.setFiles({ name: "bot.png", mimeType: "image/png", buffer: Buffer.from(png, "base64") });
  await page.waitForSelector(".crop");
  assert.match(await page.textContent(".editor-body"), /bot\.png · 300×200/);
  await page.click(".editor-buttons >> text=Set avatar");
  await page.waitForSelector(".who .avatar img:not(.mascot)");
}

await test("the avatar editor takes a photo, and Remove photo goes back to the mascot", async (page) => {
  await page.click(".photo");
  assert.equal(await page.isVisible("#avatar-editor"), true);
  assert.equal(await page.locator(".editor-head button").count(), 0, "there is no photo to remove");
  await page.focus("#avatar-editor [role=tab][aria-selected=true]");
  await page.keyboard.press("ArrowRight");
  assert.equal(await page.evaluate(() => document.activeElement.textContent), "Photo");
  await page.keyboard.press("Escape");
  assert.equal(await page.isVisible("#avatar-editor"), false);
  await pickImage(page);
  assert.equal(await page.isVisible("#avatar-editor"), false);
  await page.click(".photo");
  await page.click(".editor-head >> text=Remove photo");
  await page.waitForFunction(() => !document.querySelector(".who .avatar img:not(.mascot)"));
  assert.ok(await page.isVisible(".who .avatar .mascot"));
  assert.ok(await page.evaluate(() => calls.some(([cmd, a]) => cmd === "remove_avatar" && a.bot === "NOVA")));
});

await test("an avatar is cropped square, shows in the sidebar, and the bot menu removes it", async (page) => {
  await pickImage(page);
  const size = await page.$eval(".who .avatar img", (img) => [img.naturalWidth, img.naturalHeight]);
  assert.deepEqual(size, [256, 256]);
  assert.equal(await page.$$eval("nav button[aria-current] .avatar img", (nodes) => nodes.length), 1);
  const png = await page.evaluate(() => calls.find(([cmd]) => cmd === "set_avatar")[1].png);
  assert.ok(!png.startsWith("data:"), "the PNG goes as base64 with no data: prefix");
  await page.click("nav button[data-bot=NOVA]", { button: "right" });
  await page.click("#bot-menu >> text=Remove photo");
  await page.waitForFunction(() => !document.querySelector(".who .avatar img:not(.mascot)"));
  assert.ok(await page.isVisible(".who .avatar .mascot"));
});

await test("right-click on a bot opens the bot menu with pin, primary, unread, rename, avatar, hide, and delete", async (page) => {
  await page.click("nav button:has-text('Grok')", { button: "right" });
  await page.waitForSelector("#bot-menu:not([hidden])");
  assert.deepEqual(await page.$$eval("#bot-menu button", (n) => n.map((b) => b.textContent)),
    ["Pin", "Make primary bot", "Mark as unread", "Copy bot ID", "Rename…", "Set avatar…", "Teach wake name…", "Hide from sidebar", "Delete…"]);
  assert.equal(await page.evaluate(() => document.activeElement.textContent), "Pin");
  await page.keyboard.press("Escape");
  assert.ok(await page.isHidden("#bot-menu"));
  await page.click("nav button:has-text('Grok')", { button: "right" });
  await page.click("#bot-menu >> text=Rename…");
  await page.waitForSelector(".rename");
  assert.equal(await title(page), "Grok");
  assert.equal(await page.inputValue(".rename"), "Grok");
});

await test("Make primary bot puts the bot first with a star, and Replace moves the star", async (page) => {
  await page.click("nav button:has-text('Grok')", { button: "right" });
  await page.click("#bot-menu >> text=Make primary bot");
  await page.waitForSelector(".pins .tile .badge.star");
  assert.deepEqual(await page.$$eval(".pins .tile .name", (n) => n.map((x) => x.textContent)), ["Grok"]);
  assert.deepEqual(await page.$$eval("nav .row .name", (n) => n.map((x) => x.textContent)), ["Nova"]);
  await page.click(".pins .tile", { button: "right" });
  assert.deepEqual(await page.$$eval("#bot-menu button", (n) => n.map((b) => b.textContent)).then((l) => l.filter((t) => /Pin|Primary|Replace|Delete/.test(t))), ["Replace with different bot"]);
  await page.click("#bot-menu >> text=Replace with different bot");
  await page.waitForSelector("#palette[open]");
  assert.equal(await page.getAttribute("#palette-input", "placeholder"), "Choose the new primary bot");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.querySelector(".pins .tile .badge.star")?.closest(".tile").textContent.includes("Nova"));
  assert.deepEqual(await page.$$eval(".pins .tile .name", (n) => n.map((x) => x.textContent)), ["Nova", "Grok"]);
});

await test("a reply that comes while the mouse is down does not take the click away", async (page) => {
  await page.hover("nav button[data-bot=GROK]");
  // The clock of the page stands still, so a slow computer cannot reach the limit of a press here.
  await page.clock.install();
  await page.clock.pauseAt(Date.now() + 60_000);
  await page.mouse.down();
  await page.evaluate(() => mockReply("GROK", "Your order is here."));
  await page.waitForTimeout(150);
  await page.mouse.up();
  await page.clock.resume();
  await page.waitForSelector("#messages >> text=Your order is here.");
  // A press with no end, as on a scroll bar, holds new data for a moment only.
  await page.evaluate(() => { document.dispatchEvent(new PointerEvent("pointerdown")); mockReply("GROK", "It left Oslo."); });
  await page.waitForSelector("#messages >> text=It left Oslo.", { timeout: 5000 });
});

await test("Pin, Hide, Mark as unread, and Delete change the sidebar", async (page) => {
  const menu = async (bot, item) => { await page.click(`nav button[data-bot=${bot}]`, { button: "right" }); await page.click(`#bot-menu >> text=${item}`); };
  await menu("GROK", "Pin");
  await page.waitForSelector(".pins .tile[data-bot=GROK]");
  await menu("GROK", "Unpin");
  await page.waitForSelector("nav .row[data-bot=GROK]");
  await menu("GROK", "Mark as unread");
  await page.waitForSelector("nav .row[data-bot=GROK].is-unread .badge.unread");
  await menu("GROK", "Hide from sidebar");
  await page.waitForFunction(() => document.querySelector(".section-head")?.textContent === "Hidden bots1");
  assert.equal(await page.locator("nav .row[data-bot=GROK]").count(), 0);
  await page.click(".section-head");
  await page.waitForSelector("nav .row[data-bot=GROK]");
  await menu("GROK", "Delete");
  await page.waitForSelector("#confirm[open]");
  assert.equal(await page.textContent("#confirm-title"), "Delete Grok?");
  await page.click("#confirm >> text=Cancel");
  assert.equal(await page.locator("nav [data-bot=GROK]").count(), 1);
  await menu("GROK", "Delete");
  await page.click("#confirm-ok");
  await page.waitForFunction(() => !document.querySelector("nav [data-bot=GROK]"));
  assert.equal(await page.locator(".section-head").count(), 0);
});

await test("pinned tiles and rail icons show a hover card with the last message", async (page) => {
  await page.evaluate(() => { mockState().bots[0].pinned = true; mockEmit("changed"); });
  await page.waitForSelector(".pins .tile");
  await page.hover(".pins .tile");
  await page.waitForSelector("#hover-card:not([hidden])");
  assert.match(await page.textContent("#hover-card"), /^NovaYou have two meetings/);
  await page.mouse.move(700, 400);
  assert.ok(await page.isHidden("#hover-card"));
  await page.click("#sidebar-toggle");
  await page.waitForFunction(() => document.querySelector(".sidebar").getBoundingClientRect().width <= 64);
  await page.hover("nav .row[data-bot=GROK]");
  await page.waitForSelector("#hover-card:not([hidden])");
  const card = await page.$eval("#hover-card", (n) => n.getBoundingClientRect().left);
  const icon = await page.$eval("nav .row[data-bot=GROK]", (n) => n.getBoundingClientRect().left);
  assert.ok(card > icon + 30, `card ${card} icon ${icon}`);
});

await test("the + menu attaches text files and starts Teach a task", async (page) => {
  await page.click("#plus");
  assert.deepEqual(await page.$$eval("#plus-menu button", (n) => n.map((b) => b.textContent.trim())), ["Attach files", "Show a part of the screen", "Teach a task"]);
  await page.keyboard.press("Escape");
  assert.ok(await page.isHidden("#plus-menu"));
  await page.setInputFiles("#attach-file", { name: "notes.md", mimeType: "text/markdown", buffer: Buffer.from("Ship on Friday") });
  await page.waitForSelector(".chip");
  assert.equal(await page.textContent(".chip-name"), "notes.md");
  assert.ok(await page.$eval("#voice", (n) => n.classList.contains("send")));
  await page.fill("#prompt", "Read this");
  await page.press("#prompt", "Enter");
  await page.waitForFunction(() => calls.some(([cmd]) => cmd === "send_prompt"));
  const text = await page.evaluate(() => calls.find(([cmd]) => cmd === "send_prompt")[1].text);
  assert.equal(text, "Read this\n\nAttached file notes.md:\n```\nShip on Friday\n```");
  assert.equal(await page.locator(".chip").count(), 0);
  await page.click("#plus");
  await page.click("#teach-task");
  assert.ok(await page.evaluate(() => calls.some(([cmd, a]) => cmd === "dictate" && a.task === true)));
});

small.size = { width: 820, height: 520 };
await test("the smallest window keeps the chat, composer, and status inside", small);

dark.size = { width: 1180, height: 720 };
dark.scheme = "dark";
await test("dark mode uses the dark colours", dark);

await test("the sidebar corner shows the Crewdy mark and the crew size", async (page) => {
  assert.ok(await page.$eval("#corner .mark", (img) => img.complete && img.naturalWidth > 0));
  assert.equal(await page.textContent("#crew-size"), "2 bots in your crew");
  await page.evaluate(() => { mockState().bots.pop(); mockEmit("changed"); });
  await page.waitForFunction(() => document.getElementById("crew-size").textContent === "1 bot in your crew");
});

await test("the shortcut keys open bots, Add bot, and the shortcuts sheet", async (page) => {
  await page.keyboard.press("Alt+ArrowDown");
  assert.equal(await title(page), "Grok");
  await page.keyboard.press("Alt+ArrowDown");
  assert.equal(await title(page), "Nova");
  await page.keyboard.press("Alt+ArrowUp");
  assert.equal(await title(page), "Grok");
  await page.keyboard.press(`${mod}+Slash`);
  await page.waitForSelector("#shortcuts[open]");
  const rows = await page.$$eval(".shortcut-column li", (nodes) => nodes.length);
  assert.ok(rows >= 12, `${rows} rows`);
  await page.keyboard.press("Escape");
  await page.keyboard.press(`${mod}+KeyN`);
  await page.waitForSelector("#add-bot[open]");
  await page.keyboard.press("Escape");
  await page.keyboard.press(`${mod}+Shift+KeyM`);
  await page.waitForFunction(() => document.getElementById("toast").textContent === "Wake names paused. The microphone is off.");
});

await test("the avatar shows a pencil and an Edit avatar tip on hover", async (page) => {
  assert.equal(await page.$eval(".photo .tip", (node) => getComputedStyle(node).opacity), "0");
  await page.hover(".photo");
  await page.waitForFunction(() => getComputedStyle(document.querySelector(".photo .tip")).opacity === "1");
  assert.equal(await page.textContent(".photo .tip"), "Edit avatar");
  assert.equal(await page.$eval(".photo .edit svg", (node) => node.getBoundingClientRect().width), 22);
});

await test("the text box sends on Return, keeps Shift+Return lines, and shows the whole thread", async (page) => {
  assert.equal(await page.locator(".bubble.you").count(), 2);
  assert.equal(await page.getAttribute("#prompt", "placeholder"), "Ask Nova anything");
  assert.ok(await page.isHidden("#jump"));
  assert.ok(!(await page.$eval("#voice", (n) => n.classList.contains("send"))));
  await page.click("#prompt");
  await page.keyboard.type("Plan the launch");
  await page.keyboard.press("Shift+Enter");
  await page.keyboard.type("for Friday");
  assert.ok(await page.$eval("#voice", (n) => n.classList.contains("send")));
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.querySelectorAll(".bubble.you").length === 3);
  assert.equal(await page.locator(".bubble.you").last().textContent(), "Plan the launch\nfor Friday");
  assert.equal(await page.inputValue("#prompt"), "");
  assert.equal(await page.locator(".reply.waiting").count(), 1);
  const sent = await page.evaluate(() => calls.filter(([cmd]) => cmd === "send_prompt").map(([, a]) => a));
  assert.deepEqual(sent, [{ bot: "NOVA", text: "Plan the launch\nfor Friday" }]);
  assert.ok((await page.locator(".time").count()) >= 1);
});

await test("a failed send keeps the typed text and says why", async (page) => {
  await page.evaluate(() => { window.mockSendError = "Nova is not connected"; });
  await page.fill("#prompt", "Hello");
  await page.press("#prompt", "Enter");
  await page.waitForFunction(() => document.getElementById("toast").textContent === "Nova is not connected");
  assert.equal(await page.inputValue("#prompt"), "Hello");
});

await test("a new bot starts with its hello and a lettered choice card", async (page) => {
  await page.evaluate(() => { mockState().history = {}; mockEmit("changed"); });
  await page.waitForSelector(".empty");
  await page.evaluate(() => mockReply("NOVA", "Hey, I'm Nova. I take technical work off your plate.\nWhat do you want me focused on first?",
    ["Ship the app", "Fix bugs", "Write docs", "Plan the week"]));
  await page.waitForSelector(".ask-card");
  assert.equal(await page.getAttribute("#prompt", "placeholder"), "Type your answer, or talk about something else");
  assert.equal(await page.textContent(".ask-title"), "What do you want me focused on first?");
  assert.equal(await page.textContent(".reply"), "Hey, I'm Nova. I take technical work off your plate.");
  assert.deepEqual(await page.$$eval(".answer .key", (n) => n.map((k) => k.textContent)), ["A", "B", "C", "D", "E"]);
  assert.equal(await page.locator(".answer.other").textContent(), "ESomething else");
  await page.locator(".answer.other").click();
  assert.equal(await page.evaluate(() => document.activeElement.id), "prompt");
  await page.locator(".messages").click({ position: { x: 5, y: 5 } });
  await page.keyboard.press("b");
  await page.waitForFunction(() => document.querySelector(".bubble.you")?.textContent === "Fix bugs");
  assert.equal(await page.locator(".ask-card").count(), 0);
});

await test("an empty chat offers starters, and Share, the mic, and the wave button work", async (page) => {
  await page.evaluate(() => { mockState().history = {}; mockEmit("changed"); });
  await page.waitForSelector(".empty .starter");
  assert.deepEqual(await page.$$eval(".empty .starter", (n) => n.map((b) => b.textContent)), ["Plan my day", "Draft a message"]);
  await page.click(".empty .starter:has-text('Plan my day')");
  assert.equal(await page.inputValue("#prompt"), "Plan my day");
  await page.fill("#prompt", "");
  assert.ok(await page.isDisabled("#share"));
  await page.evaluate(() => { mockReply("NOVA", "Hi"); });
  await page.waitForFunction(() => !document.getElementById("share").disabled);
  await page.click("#chat-menu");
  await page.click("#bot-menu >> text=Copy as text");
  await page.waitForFunction(() => document.getElementById("toast").textContent === "Chat copied as text");
  await page.click("#dictate");
  await page.waitForFunction(() => document.getElementById("toast").textContent === "Talk to Nova now");
  await page.click("#voice");
  await page.waitForFunction(() => document.getElementById("voice").classList.contains("paused"));
  await page.click("#dictate");
  await page.waitForFunction(() => /Wake names are paused/.test(document.getElementById("toast").textContent));
});

await test("replies show how long the bot took, and sidebar rows show the age", async (page) => {
  assert.deepEqual(await page.$$eval(".took", (n) => n.map((t) => t.textContent)), ["Replied in 12s", "Replied in 19s"]);
  assert.equal(await page.locator(".reply").count(), 2);
  assert.match(await page.textContent("#assistants button .age"), /^[A-Z][a-z]+ \d+$/);
  assert.equal(await page.locator("#assistants button").nth(1).locator(".age").count(), 0);
  const rows = await page.$eval("#prompt", (n) => Math.round(n.getBoundingClientRect().height));
  assert.equal(rows, 36);
});

await test("Option+arrow in the text box moves the caret and keeps the bot", async (page) => {
  await page.fill("#prompt", "one");
  await page.press("#prompt", "Alt+ArrowDown");
  assert.equal(await title(page), "Nova");
});

await test("replies render Markdown as DOM, with no HTML, and links open through Crewdy", async (page) => {
  await page.evaluate(() => mockReply("NOVA", "## Plan\nUse **bold**, *soft*, and `npm test`.\n\n- one\n- two\n\n1. first\n2. second\n\n> quoted\n\n```sh\necho hi\n```\n\nSee https://example.com/docs. <img src=x onerror=alert(1)>"));
  await page.waitForSelector(".reply h4");
  const reply = page.locator(".message.them").last();
  assert.equal(await reply.locator("strong").textContent(), "bold");
  assert.equal(await reply.locator("em").textContent(), "soft");
  assert.equal(await reply.locator("p code").textContent(), "npm test");
  assert.equal(await reply.locator("ul li").count(), 2);
  assert.equal(await reply.locator("ol li").count(), 2);
  assert.equal(await reply.locator("blockquote").textContent(), "quoted");
  assert.equal(await reply.locator(".code-block pre").textContent(), "echo hi");
  assert.equal(await reply.locator("img").count(), 0);
  assert.match(await reply.locator(".reply").textContent(), /<img src=x/);
  assert.equal(await reply.locator("a").getAttribute("href"), "https://example.com/docs");
  await reply.locator("a").click();
  await reply.locator(".code-copy").click();
  await page.waitForFunction(() => document.querySelector(".code-copy").textContent === "Copied");
  const calls = await page.evaluate(() => calls.filter(([cmd]) => ["open_url", "copy_text"].includes(cmd)));
  assert.deepEqual(calls, [["open_url", { url: "https://example.com/docs" }], ["copy_text", { text: "echo hi" }]]);
});

await test("hover actions copy, read aloud, and send a prompt again", async (page) => {
  const reply = page.locator(".message.them").first();
  assert.equal(await reply.locator(".acts").evaluate((n) => getComputedStyle(n).opacity), "0");
  await reply.hover();
  await page.waitForFunction(() => getComputedStyle(document.querySelector(".message.them .acts")).opacity === "1");
  await reply.getByRole("button", { name: "Copy" }).click();
  await reply.getByRole("button", { name: "Read aloud" }).click();
  await page.locator(".message.you").first().hover();
  await page.locator(".message.you").first().getByRole("button", { name: "Send again" }).click();
  await page.waitForFunction(() => document.querySelectorAll(".bubble.you").length === 3);
  const sent = await page.evaluate(() => calls.filter(([cmd]) => ["copy_text", "speak_text", "send_prompt"].includes(cmd)));
  assert.deepEqual(sent, [["copy_text", { text: "Sunny and 18 degrees." }], ["speak_text", { bot: "NOVA", text: "Sunny and 18 degrees." }],
    ["send_prompt", { bot: "NOVA", text: "What is the weather" }]]);
  assert.equal(await page.locator(".reply.waiting .dots i").count(), 3);
  assert.match(await page.textContent(".elapsed"), /^0:0\d$/);
});

await test("the chat stays where the person scrolled and offers a jump to the latest", async (page) => {
  await page.evaluate(() => { for (let i = 0; i < 30; i += 1) mockState().history.NOVA.push({ time: 1762884100 + i, prompt: `Question ${i}`, answer: `Answer ${i}`, answered: 1762884101 + i }); mockEmit("changed"); });
  await page.waitForFunction(() => document.querySelectorAll(".bubble.you").length === 32);
  const box = page.locator("#messages");
  assert.ok(await box.evaluate((n) => n.scrollHeight - n.scrollTop - n.clientHeight < 80));
  await box.evaluate((n) => { n.scrollTop = 0; n.dispatchEvent(new Event("scroll")); });
  assert.ok(await page.isVisible("#jump"));
  await page.evaluate(() => mockReply("NOVA", "A new reply"));
  await page.waitForFunction(() => document.querySelector(".message.them:last-of-type")?.textContent.includes("A new reply") || [...document.querySelectorAll(".reply")].some((n) => n.textContent === "A new reply"));
  assert.equal(await box.evaluate((n) => n.scrollTop), 0);
  await page.click("#jump");
  await page.waitForFunction(() => { const n = document.getElementById("messages"); return n.scrollHeight - n.scrollTop - n.clientHeight < 80; });
  await page.waitForFunction(() => document.getElementById("jump").hidden);
});

await test("Cmd+K finds bots and commands by keyboard", async (page) => {
  await page.keyboard.press(`${mod}+k`);
  await page.waitForSelector("#palette[open]");
  assert.equal(await page.evaluate(() => document.activeElement.id), "palette-input");
  await page.keyboard.type("grok");
  assert.equal(await page.textContent("#palette-list li[aria-selected=true] .label"), "Grok");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.getElementById("title").textContent.endsWith("Grok"));
  assert.ok(!(await page.isVisible("#palette")));
  await page.keyboard.press(`${mod}+k`);
  await page.keyboard.type("kbs");
  assert.equal(await page.textContent("#palette-list li[aria-selected=true] .label"), "Keyboard shortcuts");
  assert.ok(!(await page.textContent("#palette-list")).includes("Sync"));
  await page.keyboard.press("Escape");
  await page.keyboard.press(`${mod}+k`);
  await page.keyboard.type("zzzz");
  assert.equal(await page.textContent("#palette-list"), "No bot, command, or message matches");
});

await test("Up recalls the last prompt and Shift+Cmd+C copies the last reply", async (page) => {
  await page.click("#prompt");
  await page.keyboard.press("ArrowUp");
  assert.equal(await page.inputValue("#prompt"), "What is on my calendar today");
  await page.locator(".messages").click({ position: { x: 5, y: 5 } });
  await page.keyboard.press(`${mod}+Shift+c`);
  await page.waitForFunction(() => document.getElementById("toast").textContent === "Last reply copied");
  assert.ok(await page.evaluate(() => calls.some(([cmd, a]) => cmd === "copy_text" && a.text.startsWith("You have two meetings"))));
});

await test("Crewdy ships the Inter font for Linux", async (page) => {
  const faces = await page.evaluate(async () => (await document.fonts.load('16px "Inter"')).length);
  assert.ok(faces >= 1);
});

await test("Rename suggests easy wake names, and a click on one opens Teach", async (page) => {
  await page.click("nav button:has-text('Grok')", { button: "right" });
  await page.click("#bot-menu >> text=Rename…");
  await page.waitForSelector("#profile .name-ideas .idea");
  const ideas = await page.$$eval("#profile .name-ideas .idea:not(.more)", (n) => n.map((x) => x.textContent));
  assert.equal(ideas.length, 4);
  assert.ok(ideas.every((name) => /^[A-Za-z]{2,20}$/.test(name) && !name.startsWith("No")));
  await page.click("#profile .name-ideas .more");
  assert.ok(await page.isVisible(".rename"));
  const pick = await page.textContent("#profile .name-ideas .idea:not(.more)");
  await page.click(`#profile .name-ideas .idea:has-text('${pick}')`);
  await page.waitForSelector("#teach[open]");
  assert.equal(await page.textContent("#teach-title"), `Rename to “${pick}”`);
});

await test("a refresh keeps the keyboard focus, the text selection, and the details tab focus", async (page) => {
  await page.focus("nav button[data-bot='GROK']");
  await page.evaluate(() => mockEmit("changed"));
  await page.waitForTimeout(100);
  assert.equal(await page.evaluate(() => document.activeElement.dataset.bot), "GROK");
  await page.evaluate(() => {
    const reply = document.querySelector(".message.them .reply") ?? document.querySelector(".bubble.you");
    getSelection().selectAllChildren(reply);
  });
  const chosen = await page.evaluate(() => getSelection().toString());
  assert.ok(chosen.length > 0);
  await page.evaluate(() => mockEmit("changed"));
  await page.waitForTimeout(100);
  assert.equal(await page.evaluate(() => getSelection().toString()), chosen);
  await page.focus(".tabs [aria-selected=true]");
  assert.deepEqual(await page.$$eval(".tabs button", (n) => n.map((b) => b.tabIndex)), [0, -1, -1, -1]);
  await page.keyboard.press("ArrowRight");
  assert.equal(await page.evaluate(() => document.activeElement.textContent), "Memories");
  assert.equal(await page.getAttribute(".tabs [aria-selected=true]", "data-key"), "tab-Memories");
  await page.keyboard.press("Home");
  assert.equal(await page.evaluate(() => document.activeElement.textContent), "Profile");
  await page.keyboard.press("End");
  assert.equal(await page.evaluate(() => document.activeElement.textContent), "Activity");
  await page.keyboard.press("ArrowRight");
  assert.equal(await page.evaluate(() => document.activeElement.textContent), "Profile");
  await page.evaluate(() => mockEmit("changed"));
  await page.waitForTimeout(100);
  assert.equal(await page.evaluate(() => document.activeElement.textContent), "Profile");
});

await test("the top bar pill pauses and resumes wake-name listening", async (page) => {
  assert.equal(await page.textContent("#listen-toggle .label"), "Listening");
  assert.equal(await page.getAttribute("#listen-toggle", "aria-pressed"), "true");
  await page.click("#listen-toggle");
  await page.waitForFunction(() => document.querySelector("#listen-toggle .label").textContent === "Paused");
  assert.ok(await page.evaluate(() => calls.some(([cmd, a]) => cmd === "set_settings" && a.settings.listening === false)));
  assert.equal(await page.getAttribute("#listen-toggle", "aria-pressed"), "false");
  await page.click("#listen-toggle");
  await page.waitForFunction(() => document.querySelector("#listen-toggle .label").textContent === "Listening");
});

await test("with no speech models the pill says so, and a click opens the Setup checklist", async (page) => {
  await page.evaluate(() => { mockState().models = false; mockEmit("changed"); });
  await page.waitForFunction(() => document.querySelector("#listen-toggle .label").textContent === "Set up speech");
  assert.equal(await page.getAttribute("#listen-toggle", "aria-pressed"), "false");
  assert.equal(await page.getAttribute("#voice", "aria-pressed"), "false");
  await shot(page, "no-models");
  await page.click("#listen-toggle");
  await page.waitForSelector("#setup[open] .check");
  assert.deepEqual(await invoked(page, "set_settings"), []);
  await page.click("#setup >> text=Done");
  await page.evaluate(() => { mockState().models = true; mockEmit("changed"); });
  await page.waitForFunction(() => document.querySelector("#listen-toggle .label").textContent === "Listening");
});

await test("Search shows in the expanded sidebar only, not on the icon rail", async (page) => {
  assert.ok(await page.isVisible("#side-search"));
  await drag(page, "sidebar-resizer", 0);
  await page.waitForFunction(() => document.querySelector(".sidebar").getBoundingClientRect().width <= 64);
  assert.ok(!(await page.isVisible("#side-search")));
  assert.ok(await page.isVisible("#side-add"));
});

await test("Search and Add sit on the top bar line, inside the sidebar, as round buttons", async (page) => {
  await page.evaluate(() => document.documentElement.classList.add("mac"));
  const toggle = await page.locator("#sidebar-toggle").boundingBox();
  const sidebar = await page.locator(".sidebar").boundingBox();
  for (const id of ["side-search", "side-add"]) {
    const box = await page.locator(`#${id}`).boundingBox();
    assert.equal(Math.round(box.y + box.height / 2), Math.round(toggle.y + toggle.height / 2), id);
    assert.equal(Math.round(box.height), Math.round(toggle.height), id);
    assert.ok(box.x + box.width <= sidebar.x + sidebar.width, `${id} ends inside the sidebar`);
    assert.equal(await page.$eval(`#${id}`, (node) => getComputedStyle(node).borderRadius), "50%");
  }
});

await test("each bot row has a three-dot button that opens the bot menu", async (page) => {
  const row = page.locator("nav .row").nth(1);
  assert.equal(await row.locator(".more").evaluate((node) => getComputedStyle(node).opacity), "0");
  await row.hover();
  assert.equal(await row.locator(".more").evaluate((node) => getComputedStyle(node).opacity), "1");
  const before = await title(page);
  await row.locator(".more").click();
  assert.ok(await page.isVisible("text=Make primary bot"));
  assert.equal(await title(page), before, "the click does not open the bot");
});

await test("with no bots the welcome starts Add bot, and the new bot opens with Teach", async (page) => {
  await page.evaluate(() => { const v = mockState(); v.bots = []; v.history = {}; v.page = ""; mockEmit("changed"); });
  await page.waitForSelector("text=Welcome to Crewdy");
  assert.equal(await page.$$eval("nav .row", (rows) => rows.map((r) => r.getAttribute("aria-label")).join()), "Add your first bot");
  assert.ok(await page.isVisible("nav .add-first .add-avatar svg"));
  assert.equal(await width(page, ".details"), 0);
  for (const id of ["composer", "details-toggle"]) assert.ok(!(await page.isVisible(`#${id}`)), id);
  await page.click("text=Add your first bot");
  await page.waitForSelector("#add-bot[open]");
  await page.fill("#add-name", "Ziggy");
  await page.click("#add-submit");
  await page.waitForSelector("#teach[open]");
  assert.equal(await page.textContent("#teach-title"), "Teach “Ziggy”");
  await page.click("#teach-cancel");
  assert.equal(await title(page), "Ziggy");
  assert.ok(await page.isVisible("#composer"));
  assert.ok((await width(page, ".details")) > 0);
});

await test("an open bot brings back the chat and the details panel", async (page) => {
  await page.evaluate(() => { mockState().page = ""; mockEmit("changed"); });
  await page.waitForSelector("text=Choose a bot");
  assert.equal(await width(page, ".details"), 0);
  await page.click("nav .row >> nth=0");
  assert.ok(await page.isVisible("#composer"));
  assert.ok((await width(page, ".details")) > 0);
});

const messages = (page) => page.locator("#messages");
const atBottom = (page) => messages(page).evaluate((n) => n.scrollHeight - n.scrollTop - n.clientHeight < 80);

await test("a reply streams in with no redraw, and Stop ends the turn", async (page) => {
  assert.ok(await page.isHidden("#stop"));
  await ask(page, "Write the plan");
  await page.waitForSelector("#stop:not([hidden])");
  assert.equal(await page.getAttribute("#prompt", "placeholder"), "Add a message. Nova reads it next.");
  await page.waitForFunction(() => document.querySelector(".status-card").textContent.includes("Working"));
  assert.ok(await page.isVisible(".status-card >> text=Stop"));
  await page.evaluate(() => { window.firstTurn = document.querySelector(".turn"); mockStream("NOVA", "First part.\n\nSecond"); });
  await page.waitForFunction(() => document.querySelector(".live .reply")?.textContent === "First part.Second");
  await page.evaluate(() => { window.firstBlock = document.querySelector(".live .reply p"); getSelection().selectAllChildren(firstBlock); });
  const views = await page.evaluate(() => calls.filter(([cmd]) => cmd === "view").length);
  await page.evaluate(() => mockStream("NOVA", "First part.\n\nSecond part with **bold**."));
  await page.waitForSelector(".live strong");
  assert.ok(await page.evaluate(() => firstBlock.isConnected && firstTurn.isConnected), "the first block stays");
  assert.equal(await page.evaluate(() => getSelection().toString().trim()), "First part.");
  assert.ok(await page.evaluate(() => calls.filter(([cmd]) => cmd === "view").length) <= views + 1, "a stream event reads no view");
  await shot(page, "stream");
  await page.click("#stop");
  await page.waitForSelector(".turn-error >> text=You stopped this turn");
  assert.ok(await page.isHidden("#stop"));
  assert.match(await page.textContent(".status-card"), /Interrupted/);
});

await test("a prompt sent while the bot works waits as Queued", async (page) => {
  await ask(page, "First job");
  await page.waitForSelector("#stop:not([hidden])");
  await ask(page, "Second job");
  await page.waitForSelector(".queued");
  assert.equal(await page.locator(".reply.waiting").count(), 1);
  await page.evaluate(() => mockReply("NOVA", "First is ready."));
  await page.waitForFunction(() => !document.querySelector(".queued"));
  assert.equal(await page.locator(".reply.waiting").count(), 1);
  assert.equal(await page.locator(".bubble.you").count(), 4);
});

await test("a stream keeps the place of a person who scrolled up", async (page) => {
  await page.evaluate(() => { for (let i = 0; i < 20; i += 1) mockReply("NOVA", `Answer ${i}`); });
  await ask(page, "Go");
  await page.waitForSelector(".reply.waiting");
  await messages(page).evaluate((n) => { n.scrollTop = 200; });
  await page.waitForSelector("#jump:not([hidden])");
  await page.evaluate(() => mockStream("NOVA", "Line\n\n".repeat(40)));
  await page.waitForFunction(() => document.querySelectorAll(".live p").length === 40);
  assert.equal(await messages(page).evaluate((n) => n.scrollTop), 200);
  await page.click("#jump");
  await page.waitForFunction(() => document.getElementById("jump").hidden);
  await page.evaluate(() => mockStream("NOVA", "Line\n\n".repeat(80)));
  await page.waitForFunction(() => document.querySelectorAll(".live p").length === 80);
  assert.ok(await atBottom(page));
});

await test("a tool shows as one closed line that opens to its input, output, and who approved it", async (page) => {
  await ask(page, "Check the build");
  await page.waitForSelector(".reply.waiting");
  await page.evaluate(() => { mockTool("NOVA", { input: "npm test\nnpm run lint" }); });
  await page.waitForSelector(".call");
  assert.equal(await page.$eval(".call", (n) => n.open), false);
  assert.equal(await page.textContent(".call summary"), "Commandnpm testRunning");
  await page.evaluate(() => mockTool("NOVA", { id: "call-1", status: "done", output: "12 passed", who: "rule" }));
  await page.waitForFunction(() => document.querySelector(".call-status").textContent === "Done");
  await page.click(".call summary");
  assert.match(await page.textContent(".call-body"), /npm run lint.*12 passed.*Allowed by a rule/s);
  await page.evaluate(() => { for (const [id, who, status] of [["call-2", "sandbox", "done"], ["call-3", "agent review", "done"], ["call-4", "no answer", "refused"], ["call-5", "you", "failed"], ["call-6", "you", "done"]]) mockTool("NOVA", { id, who, status, input: `step ${id}`, output: "ok" }); });
  await page.waitForSelector(".calls-more");
  assert.equal(await page.locator(".call").count(), 5);
  await page.click(".calls-more");
  assert.equal(await page.locator(".call").count(), 6);
  assert.equal(await page.$eval(".call", (n) => n.open), true, "an open card stays open");
  assert.deepEqual(await page.$$eval(".call-who", (n) => n.map((w) => w.textContent)), ["Allowed by a rule", "Ran in the sandbox", "Checked by the agent",
    "Refused, because no answer came in time", "Allowed by you", "Allowed by you"]);
  await shot(page, "tools");
});

async function approvals(page, name) {
  await ask(page, "Tidy the folder");
  await page.waitForSelector(".reply.waiting");
  await page.focus("#prompt");
  await page.evaluate(() => mockAsk("NOVA", "touch notes.txt\nls -la"));
  await page.waitForSelector(".approval");
  assert.equal(await page.evaluate(() => document.activeElement.id), "prompt", "the card does not take the focus");
  assert.equal(await page.textContent(".approval-title"), "Run a command");
  assert.equal(await page.textContent(".approval-detail"), "touch notes.txt\nls -la");
  assert.match(await page.textContent(".approval .expires"), /^Expires in 10 min$/);
  assert.deepEqual(await page.$$eval(".approval button", (n) => n.map((b) => b.textContent)), ["Refuse", "Always allow this command", "Allow once"]);
  assert.match(await page.textContent(".status-card"), /Needs your approval/);
  assert.equal(await page.textContent(".call-status"), "Waiting");
  assert.equal(await page.textContent("nav [data-bot=NOVA] .badge.needs"), "1");
  assert.ok(await atBottom(page), "the whole card is in view");
  await shot(page, name);
  await page.click(".approval >> text=Always allow");
  await page.waitForFunction(() => !document.querySelector(".approval"));
  assert.deepEqual(await page.evaluate(() => calls.find(([cmd]) => cmd === "decide_approval")[1].decision), "always");
  await page.waitForFunction(() => document.querySelector("[data-group=rules] summary").textContent === "Rules1");
  await page.evaluate(() => { mockTool("NOVA", { id: "call-1", status: "done" }); mockAsk("NOVA", "rm -r build", { sensitive: "delete", title: "Delete files" }); });
  await page.waitForSelector(".approval-why");
  assert.equal(await page.textContent(".approval-why"), "This deletes something, so Crewdy asks you each time.");
  assert.deepEqual(await page.$$eval(".approval button", (n) => n.map((b) => b.textContent)), ["Refuse", "Allow once"]);
  await shot(page, `${name}-delete`);
  await page.click(".approval >> text=Refuse");
  await page.waitForFunction(() => document.querySelectorAll(".call-status")[1].textContent === "Refused");
  assert.equal(await page.locator(".call-who").nth(1).textContent(), "Refused by you");
}
await test("a bot asks before it acts, and the tool card is the receipt", (page) => approvals(page, "approval"));
const darkApproval = (page) => approvals(page, "approval-dark");
darkApproval.size = { width: 820, height: 640 };
darkApproval.scheme = "dark";
await test("the approval card fits a narrow dark window", darkApproval);

await test("an approval of another bot shows a badge and a bar that opens its chat", async (page) => {
  await page.evaluate(() => { mockState().history.GROK = [{ time: 1762884000, prompt: "Send the mail" }]; mockAsk("GROK", "mail sam", { sensitive: "message", title: "Send a message" }); });
  await page.waitForSelector("#needs-bar:not([hidden])");
  assert.equal(await page.textContent("#needs-bar .label"), "Grok waits for your approval: Send a message");
  assert.equal(await page.textContent("nav [data-bot=GROK] .preview"), "Needs your approval");
  await shot(page, "needs-bar");
  await page.click("#needs-bar");
  await page.waitForSelector(".approval");
  assert.equal(await title(page), "Grok");
  assert.ok(await page.isHidden("#needs-bar"));
});

await test("a failed turn shows the error and its fix, and Try again sends it again", async (page) => {
  await page.evaluate(() => { mockState().bots[0].harness = "codex"; });
  await ask(page, "Book a table");
  await page.waitForSelector(".reply.waiting");
  await page.evaluate(() => { mockTool("NOVA", { input: "open the site", status: "done", who: "you" }); mockFail("NOVA", "Codex is signed out"); });
  await page.waitForSelector(".turn-error");
  assert.equal(await page.textContent(".turn-error"), "Codex is signed outRun codex login in a terminal, then check again.Already done: Command (open the site).Copy the commandTry again");
  await page.fill("#prompt", "My draft");
  await shot(page, "failed");
  // A redraw between two fast clicks makes a new button.
  await page.evaluate(() => {
    const again = () => document.querySelector(".turn-error [data-key^=again]")?.click();
    again(); mockState().harnesses[0].version = "9"; redraw(); again();
  });
  await page.waitForSelector(".reply.waiting");
  assert.equal((await invoked(page, "retry")).length, 1);
  assert.equal(await page.locator(".turn-error >> text=Try again").count(), 0, "a new turn is on its way");
  assert.equal(await page.inputValue("#prompt"), "My draft", "the draft stays");
  assert.equal(await page.locator(".bubble.you").last().textContent(), "Book a table");
  await page.click("nav button[data-bot=GROK]");
  assert.equal(await page.inputValue("#prompt"), "");
  await page.click("nav button[data-bot=NOVA]");
  assert.equal(await page.inputValue("#prompt"), "My draft");
});

await test("a reply shows its agent, model, time, and tokens on hover and on focus, and a note is a quiet line", async (page) => {
  const meta = page.locator(".meta").first();
  assert.match(await meta.textContent(), /^Claude Code · claude-opus-5-6 · .+ · 1,200 tokens in, 80 out$/);
  const opacity = () => meta.evaluate((n) => getComputedStyle(n).opacity);
  assert.equal(await opacity(), "0");
  await page.locator(".message.them").first().hover();
  await page.waitForFunction(() => getComputedStyle(document.querySelector(".meta")).opacity === "1");
  await shot(page, "meta");
  await page.mouse.move(5, 300);
  await page.waitForFunction(() => getComputedStyle(document.querySelector(".meta")).opacity === "0");
  await page.locator(".message.them .act").first().focus();
  await page.waitForFunction(() => getComputedStyle(document.querySelector(".meta")).opacity === "1");
  await page.evaluate(() => { mockState().history.NOVA.push({ time: 1762884100, answer: "Switched to Codex", status: "note" }); mockEmit("changed"); });
  await page.waitForSelector(".note-line");
  assert.equal(await page.textContent(".note-line"), "Switched to Codex");
  assert.match(await page.textContent("nav [data-bot=NOVA] .preview"), /two meetings/);
});

const fill = (page, chat, count) => page.evaluate(([chat, count]) => {
  mockState().history[chat] = Array.from({ length: count }, (_, i) => ({ time: 1762000000 + i * 60, prompt: `Question ${i}`, answer: `Answer ${i} with **bold** text.`, answered: 1762000005 + i * 60 }));
  mockEmit("changed");
}, [chat, count]);

await test("older messages load at the top and the place stays, in a chat of 5,000 messages", async (page) => {
  await fill(page, "NOVA", 2500);
  await page.waitForFunction(() => document.querySelectorAll(".turn").length === 100);
  assert.ok(await atBottom(page));
  // Each round goes to the top. The turn that was first must stay where it was on screen.
  for (let loaded = 200; loaded <= 2500; loaded += 100) {
    const moved = await page.evaluate(async (loaded) => {
      const box = document.getElementById("messages");
      const turn = box.querySelector(".turn");
      const top = () => turn.querySelector(".bubble").getBoundingClientRect().top;
      box.scrollTop = 0;
      const before = top();
      while (document.querySelectorAll(".turn").length < loaded) await new Promise((next) => setTimeout(next, 5));
      return Math.abs(top() - before);
    }, loaded);
    assert.ok(moved < 2, `the place moved ${moved} px at ${loaded} turns`);
  }
  await messages(page).evaluate((n) => { n.scrollTop = 0; });
  await page.waitForFunction(() => !document.querySelector(".older"));
  // A computer that does other work can stop for a moment, so the best of three counts.
  const ms = await page.evaluate(async () => {
    const times = [];
    for (const text of ["One more", "Two more", "Three more"]) {
      const start = performance.now();
      mockReply("NOVA", text);
      while (!document.querySelector(".turn:last-child")?.textContent.includes(text)) await new Promise((next) => setTimeout(next, 1));
      times.push(performance.now() - start);
    }
    return Math.min(...times);
  });
  assert.equal(await page.locator(".turn").count(), 2503);
  assert.ok(ms < 500, `a new reply took ${Math.round(ms)} ms with every message on the page`);
  await ask(page, "Go");
  await page.waitForSelector(".reply.waiting");
  const line = await page.evaluate(async () => {
    const start = performance.now();
    mockStream("NOVA", "A new line");
    while (document.querySelector(".live .reply")?.textContent !== "A new line") await new Promise((next) => requestAnimationFrame(next));
    document.getElementById("messages").scrollHeight;
    return performance.now() - start;
  });
  assert.ok(line < 150, `a line of a reply took ${Math.round(line)} ms with every message on the page`);
});

await test("Search finds messages in every chat, and a click opens the chat at the message", async (page) => {
  await fill(page, "GROK", 250);
  await page.click("#side-search");
  await page.keyboard.type("question 37");
  await page.waitForSelector(".palette-group >> text=Messages");
  assert.equal(await page.textContent("#palette-list li[aria-selected=true] .label"), "Question 37");
  await shot(page, "search");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".turn.found");
  assert.equal(await title(page), "Grok");
  assert.equal(await page.textContent(".turn.found .bubble.you"), "Question 37");
  const [turn, box] = await Promise.all([page.locator(".turn.found").boundingBox(), messages(page).boundingBox()]);
  assert.ok(turn.y >= box.y && turn.y + turn.height <= box.y + box.height, "the message is on screen");
});

await test("the role and the instructions save when the person leaves the box, and a refresh keeps the typed text", async (page) => {
  const role = page.getByLabel("Role");
  const instructions = page.locator("#profile").getByLabel("Instructions");
  await page.waitForFunction(() => !document.querySelector(".profile-editor textarea").disabled);
  await role.fill("Travel planner");
  await instructions.click();
  await page.waitForFunction(() => document.querySelector(".profile-state").textContent === "Saved");
  assert.deepEqual(await page.evaluate(() => calls.find(([cmd]) => cmd === "set_bot_profile")[1]), { bot: "NOVA", role: "Travel planner", instructions: "" });
  await instructions.type("Ask before you book");
  assert.match(await page.textContent(".profile-state"), /Not saved yet/);
  await page.evaluate(() => { mockState().lines[0] = "Nova finished"; mockEmit("changed"); });
  await page.waitForFunction(() => document.getElementById("status").textContent === "Nova finished");
  await page.keyboard.type(".");
  assert.equal(await instructions.inputValue(), "Ask before you book.");
  await page.evaluate(() => { window.mockProfileError = "The instructions are too long"; });
  await role.click();
  await page.waitForFunction(() => document.querySelector(".profile-state").textContent === "The instructions are too long");
  await page.evaluate(() => { window.mockProfileError = ""; });
  await instructions.click();
  await role.click();
  await page.waitForFunction(() => document.querySelector(".profile-state").textContent === "Saved");
  await shot(page, "profile");
  await page.click("nav button[data-bot=GROK]");
  await page.click("nav button[data-bot=NOVA]");
  await page.waitForFunction(() => document.querySelector(".profile-editor textarea").value === "Ask before you book.");
});

await test("rules show in plain words, change their level, and go away", async (page) => {
  await page.evaluate(async () => {
    for (const [bot, tool, level] of [["NOVA", "Shell: git status", "allow"], ["NOVA", "Shell: npm test && ls", "allow"], ["GROK", "WebSearch", "never"]]) await window.__TAURI__.core.invoke("set_rule", { bot, tool, level });
  });
  await page.click("nav button[data-bot=GROK]");
  await page.click("nav button[data-bot=NOVA]");
  await page.waitForFunction(() => document.querySelector("[data-group=rules] summary").textContent === "Rules2");
  await page.click("[data-group=rules] summary");
  assert.deepEqual(await page.$$eval(".rule-text", (n) => n.map((t) => t.textContent)), ["Run git status", "Run npm test && ls"]);
  await shot(page, "rules");
  await page.selectOption("select[aria-label='Rule for Run this command: git status']", "ask");
  await page.waitForFunction(() => calls.some(([cmd, a]) => cmd === "set_rule" && a.level === "ask"));
  await page.click("[aria-label='Remove the rule Run this command: git status']");
  await page.waitForFunction(() => document.querySelectorAll(".rule").length === 1);
  await page.keyboard.press(`${mod}+Comma`);
  await page.click("#settings-nav >> text=Rules");
  await page.waitForSelector(".rules-of");
  assert.deepEqual(await page.$$eval(".rules-of", (n) => n.map((b) => [b.querySelector(".rules-name").textContent, b.querySelector(".rule-text").textContent])),
    [["Nova", "Run npm test && ls"], ["Grok", "Search the web"]]);
  await shot(page, "settings-rules");
});

await test("the chat menu exports the chat and deletes it after a question", async (page) => {
  await page.click("#chat-menu");
  assert.deepEqual(await page.$$eval("#bot-menu button", (n) => n.map((b) => b.textContent)), ["Copy as text", "Export chat", "Ask on the side", "Past side chats", "Delete chat…"]);
  const [menu, button] = await Promise.all(["#bot-menu", "#chat-menu"].map((s) => page.locator(s).boundingBox()));
  assert.equal(Math.round(menu.x + menu.width), Math.round(button.x + button.width), "the menu ends at its button");
  await shot(page, "chat-menu");
  await page.click("#bot-menu >> text=Export chat");
  await page.waitForFunction(() => document.getElementById("toast").textContent === "Chat saved to /Users/me/Downloads/Nova chat.md");
  await page.click("#chat-menu");
  await page.click("#bot-menu >> text=Delete chat…");
  await page.waitForSelector("#confirm[open]");
  await page.click("#confirm >> text=Cancel");
  assert.equal(await page.locator(".turn").count(), 2);
  await page.click("#chat-menu");
  await page.click("#bot-menu >> text=Delete chat…");
  await page.click("#confirm-ok");
  await page.waitForSelector(".empty");
  await page.click("#chat-menu");
  assert.ok(await page.isDisabled("#bot-menu >> text=Export chat"));
});

async function activityLog(page) {
  await page.evaluate(() => {
    mockAudit(Array.from({ length: 150 }, (_, i) => ({ id: 150 - i, time: 1762884000 - i * 60, bot: i % 3 ? "NOVA" : "GROK", tool: i % 2 ? "Shell" : "WebSearch", kind: i % 2 ? "decision" : "result",
      input: i % 2 ? "git push origin main --force-with-lease --tags" : "weather in Pune", result: i % 5 ? "allowed" : "refused", who: ["you", "rule", "sandbox", "agent review", "no answer"][i % 5] })));
  });
  await page.keyboard.press(`${mod}+Comma`);
  await page.click("#settings-nav >> text=Activity log");
  await page.waitForSelector(".log tbody tr");
  assert.equal(await page.locator(".log tbody tr").count(), 100);
  assert.deepEqual(await page.$$eval(".log th", (n) => n.map((h) => h.textContent)), ["Time", "Bot", "Tool", "What", "Result", "Who"]);
  await shot(page, `log-${page.viewportSize().width}`);
  await page.click("#settings >> text=Load more");
  await page.waitForFunction(() => document.querySelectorAll(".log tbody tr").length === 150);
  assert.ok(!(await page.isVisible("#settings >> text=Load more")));
  await page.selectOption("select[aria-label=Bot]", "GROK");
  await page.waitForFunction(() => document.querySelectorAll(".log tbody tr").length === 50);
  await page.selectOption("select[aria-label=Tool]", "Shell");
  await page.waitForFunction(() => document.querySelectorAll(".log tbody tr").length === 25);
  await page.click("#settings >> text=Export CSV");
  await page.waitForFunction(() => document.getElementById("settings-status").textContent === "Saved to /Users/me/Downloads/Crewdy activity log.csv");
  await page.selectOption("select[aria-label='Keep the log']", "30");
  await page.click("#settings-nav >> text=Privacy");
  await page.selectOption("select[aria-label='Keep chats']", "90");
  await page.waitForFunction(() => mockSettings().audit_days === 30 && mockSettings().history_days === 90);
  await inside(page, "#settings");
}
await test("the activity log filters, loads more, exports, and keeps the days", activityLog);
const smallLog = (page) => activityLog(page);
smallLog.size = { width: 820, height: 520 };
smallLog.scheme = "dark";
await test("the activity log fits the smallest window in dark mode", smallLog);

await test("a notice from another chat opens that chat, and an urgent one stays until its approval ends", async (page) => {
  await page.evaluate(() => mockEmit("notice", { chat: "GROK", title: "Grok", text: "The report is ready.", level: "info" }));
  await page.waitForSelector(".notice");
  await page.evaluate(() => mockEmit("notice", { chat: "GROK", title: "Grok asks: run a command", text: "rm x", level: "urgent" }));
  await shot(page, "notices");
  // The same line shows once, and an older plain line leaves before an urgent one.
  await page.evaluate(() => { for (const text of ["a", "b", "b", "c"]) mockEmit("notice", { chat: "GROK", title: "Grok", text, level: "info" }); });
  assert.deepEqual(await page.$$eval(".notice .muted", (nodes) => nodes.map((node) => node.textContent)), ["rm x", "b", "c"]);
  await page.click(".notice.info .notice-text");
  await page.waitForFunction(() => document.getElementById("title").textContent.endsWith("Grok"));
  await page.waitForFunction(() => !document.querySelector(".notice"));
});

await test("a screen reader hears one line when a reply ends, and not each word", async (page) => {
  assert.equal(await page.getAttribute("#messages", "aria-live"), "off");
  await ask(page, "Hello");
  await page.waitForSelector(".reply.waiting");
  await page.evaluate(() => mockStream("NOVA", "Hi the"));
  await page.waitForSelector(".live:not([hidden])");
  assert.equal(await page.textContent("#announcer"), "");
  await page.evaluate(() => mockReply("NOVA", "Hi there."));
  await page.waitForFunction(() => document.getElementById("announcer").textContent === "Nova replied: Hi there.");
});

const face = (page, selector) => page.getAttribute(`${selector} img`, "src");

await test("each bot shows its mascot, and a rename changes the letter", async (page) => {
  assert.equal(await face(page, "nav button[data-bot=NOVA]"), "brand/mascot/N/cobalt.webp");
  assert.equal(await face(page, "nav button[data-bot=GROK]"), "brand/mascot/G/terracotta.webp");
  for (const place of ["#title", ".who", ".status-art"]) assert.equal(await face(page, place), "brand/mascot/N/cobalt.webp", place);
  assert.ok(await page.$$eval(".avatar img", (images) => images.every((image) => image.complete && image.naturalWidth === 256)), "an image did not load");
  await page.evaluate(() => { mockState().bots[0].name = "Ziggy"; mockEmit("changed"); });
  await page.waitForSelector(".who img[src='brand/mascot/Z/cobalt.webp']");
  // Chat and notices have the same face.
  await page.keyboard.press(`${mod}+KeyK`);
  assert.equal(await face(page, "#palette-list li[role=option]"), "brand/mascot/Z/cobalt.webp");
});

await test("the Mascot tab sets one of 16 colors with the keyboard, and removes the photo", async (page) => {
  await pickImage(page);
  await page.click(".photo");
  assert.deepEqual(await page.$$eval("#avatar-editor [role=tab]", (n) => n.map((b) => b.textContent)), ["Mascot", "Photo"]);
  assert.equal(await page.locator(".color input").count(), 16);
  assert.equal(await page.evaluate(() => document.activeElement.ariaLabel), "Cobalt");
  assert.match(await page.textContent(".editor-body"), /The mascot replaces the photo/);
  await page.keyboard.press("ArrowRight");
  assert.equal(await page.evaluate(() => document.activeElement.ariaLabel), "Ice blue");
  assert.equal(await page.textContent(".editor-body .center"), "Ice blue");
  assert.deepEqual(await invoked(page, "set_mascot"), [], "the arrows only choose");
  await shot(page, "mascot-editor");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".who img[src='brand/mascot/N/ice-blue.webp']");
  assert.deepEqual(await invoked(page, "set_mascot"), [{ bot: "NOVA", color: "ice-blue" }]);
  assert.equal(await page.isVisible("#avatar-editor"), false);
  assert.equal(await page.evaluate(() => document.activeElement.className), "photo", "the focus goes back to the avatar");
});

await test("a skipped wake name starts the interview once, and Skip ends it with no trace", async (page) => {
  await page.click("#side-add");
  await page.click("#bot-menu >> text=New bot…");
  await page.fill("#add-name", "Ziggy");
  await page.click("#add-submit");
  await page.waitForSelector("#teach[open]");
  assert.deepEqual(await invoked(page, "start_interview"), [], "the interview waits for the wake name step");
  await page.click("#teach-cancel");
  await page.waitForSelector("#interview:not([hidden])");
  assert.deepEqual(await invoked(page, "start_interview"), [{ bot: "BOT1" }]);
  assert.equal(await page.locator(".bubble.you").count(), 0, "an empty prompt has no bubble");
  assert.match(await page.textContent("#interview"), /Ziggy has a few questions first/);
  await page.click("#interview button");
  await page.waitForSelector(".empty .starters");
  assert.deepEqual(await invoked(page, "stop_turn"), [{ chat: "BOT1" }]);
  assert.ok(await page.isHidden("#interview"));
  assert.match(await page.textContent(".status-card"), /Asleep/);
  assert.equal(await page.textContent("nav button[data-bot=BOT1] .preview"), "No messages yet");
  // Teach again is not a new bot.
  await page.click(".card.wake button");
  await page.click("#teach-cancel");
  assert.equal((await invoked(page, "start_interview")).length, 1);
});

await test("the interview shows the questions, and Skip after them stays after a reload", async (page) => {
  await page.evaluate(() => {
    mockState().history.NOVA = [];
    __TAURI__.core.invoke("start_interview", { bot: "NOVA" });
    mockReply("NOVA", "Hi, I am Nova. What do you do? What do you want from me? How do you like your answers?");
  });
  await page.waitForSelector(".message.latest >> text=Hi, I am Nova");
  await page.waitForSelector("#interview:not([hidden])");
  await shot(page, "interview");
  await page.click("#interview button");
  assert.ok(await page.isHidden("#interview"));
  assert.equal(await page.evaluate(() => document.activeElement.id), "prompt");
  assert.deepEqual(await invoked(page, "stop_turn"), [], "a finished turn needs no stop");
  assert.ok(await page.isVisible(".message.latest"));
  await page.evaluate(() => mockEmit("changed"));
  await page.waitForTimeout(100);
  assert.ok(await page.isHidden("#interview"));
  assert.equal(await page.evaluate(() => JSON.parse(localStorage.getItem("skipped-interviews")).length), 1);
});

await test("an answer to the interview closes the bar, and the bot can then check the facts", async (page) => {
  await page.evaluate(() => {
    mockState().history.NOVA = [];
    __TAURI__.core.invoke("start_interview", { bot: "NOVA" });
    mockReply("NOVA", "Hi, I am Nova. What do you do?");
  });
  await page.waitForSelector("#interview:not([hidden])");
  await ask(page, "I make desk lamps");
  assert.ok(await page.isHidden("#interview"));
  await page.evaluate(() => {
    mockTool("NOVA", { name: "remember", input: JSON.stringify({ text: "Makes desk lamps", evidence: "I make desk lamps" }), status: "done", who: "Crewdy", output: "Proposed as memory 1." });
    mockReply("NOVA", "You make desk lamps. I can plan launches, write listings, and track orders. Is this right?", ["Sounds right", "Something's off"]);
  });
  await page.waitForSelector(".ask-card >> text=Sounds right");
  assert.equal(await page.textContent(".call-name"), "Remember");
  assert.equal(await page.textContent(".call-input"), "Makes desk lamps");
  await page.click(".call summary");
  assert.match(await page.textContent(".call-body"), /You saidI make desk lamps/);
  assert.equal(await page.textContent(".call-who"), "Changes only what Crewdy keeps, so it needs no approval");
  // The chat was at its end, so the question below the open call stays in view.
  await page.waitForFunction(() => { const box = document.getElementById("messages"); return box.scrollHeight - box.scrollTop - box.clientHeight < 2; });
  await shot(page, "interview-facts");
});

await test("the Memories tab has a card for each proposal that one question of the chat covers", async (page) => {
  await tab(page, "Memories");
  await page.evaluate(() => { mockMemory({ text: "Makes desk lamps", author: "NOVA", source: "NOVA", confirmed: false }); mockEmit("changed"); });
  await page.waitForSelector("[data-key=asked-in-chat]");
  await ask(page, "I make desk lamps");
  await page.evaluate(() => mockReply("NOVA", "You make desk lamps. Is this right?", ["Sounds right", "Something's off"]));
  await page.waitForSelector("#profile .proposal >> text=Makes desk lamps");
  assert.equal(await page.locator("[data-key=asked-in-chat]").count(), 0);
});

await test("Memories: add, see why, edit, turn off for one bot, and delete", async (page) => {
  await page.evaluate(() => mockMemory({ text: "Lives in Pune", author: "learned", source: "GROK", evidence: "I moved to Pune last year" }));
  await tab(page, "Memories");
  await page.waitForSelector(".item >> text=Lives in Pune");
  assert.match(await page.textContent(".item"), /All bots · Learned in your chat with Grok · /);
  await page.click(".why summary");
  await page.waitForSelector(".said-line >> text=You said: “I moved to Pune last year”");
  await page.getByLabel("Add a memory").fill("Likes window seats");
  await page.selectOption("[aria-label='Who gets it']", "NOVA");
  await page.press(".memory-form button", "Enter");
  await page.waitForSelector(".item >> text=Likes window seats");
  assert.deepEqual(await invoked(page, "add_memory"), [{ bot: "NOVA", text: "Likes window seats" }]);
  assert.equal(await page.inputValue("[data-key=memory-new]"), "");
  assert.match(await page.locator(".item").first().textContent(), /Only this bot · Added by you/);
  await page.click("[aria-label='Edit: Likes window seats']");
  assert.equal(await page.evaluate(() => document.activeElement.dataset.key), "memory-edit");
  await page.keyboard.press("End");
  await page.keyboard.type(" on trains");
  // A redraw keeps the text and the caret of the edit.
  await page.evaluate(() => { mockState().bots[1].name = "Grokky"; mockEmit("changed"); });
  await page.waitForSelector("nav .name >> text=Grokky");
  assert.equal(await page.inputValue("[data-key=memory-edit]"), "Likes window seats on trains");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".item-text >> text=Likes window seats on trains");
  await page.locator(".item:has-text('Pune') .switch").click();
  await page.waitForSelector(".item.is-off");
  assert.equal((await invoked(page, "set_memory_off"))[0].off, true);
  await shot(page, "memories");
  await page.click("[aria-label='Delete: Lives in Pune']");
  assert.match(await page.textContent("#confirm-text"), /All bots forget “Lives in Pune”/);
  await page.click("#confirm-ok");
  await page.waitForFunction(() => document.querySelectorAll(".item").length === 1);
  assert.equal(await page.evaluate(() => document.activeElement.dataset.key), "memory-new", "the focus stays in the tab");
});

await test("a memory that a bot proposes comes first, with Yes and No", async (page) => {
  await page.evaluate(() => {
    mockMemory({ text: "Has a dog", author: "bot", source: "NOVA", evidence: "my dog Rex", confirmed: false });
    mockMemory({ text: "Hates mornings", author: "bot", source: "NOVA", evidence: "not before 10", confirmed: false });
    mockMemory({ text: "Drinks tea" });
  });
  await tab(page, "Memories");
  // The chat of the bot asks about its own ones, so the tab only points there.
  await page.waitForFunction(() => document.querySelectorAll("#messages .proposals .proposal").length === 2);
  await page.waitForSelector("#profile .line-button >> text=2 memories wait for your approval");
  assert.deepEqual(await page.$$eval("#profile .item-text", (n) => n.map((p) => p.textContent)), ["Drinks tea"]);
  assert.match(await page.locator("#messages .proposal").last().textContent(), /You said: “not before 10”/);
  await shot(page, "proposals");
  await page.click("#profile [data-key=asked-in-chat]");
  assert.equal(await page.evaluate(() => document.activeElement.textContent), "Yes");
  await page.locator("#messages .proposal").last().getByRole("button", { name: "No" }).click();
  await page.waitForSelector("#profile .line-button >> text=1 memory waits for your approval");
  await page.click("#messages .proposal >> text=Yes");
  await page.waitForFunction(() => !document.querySelector(".proposal"));
  assert.deepEqual(await page.$$eval("#profile .item-text", (n) => n.map((p) => p.textContent)), ["Drinks tea", "Has a dog"]);
  // A question from another chat has no place in this one, so its card is in the tab.
  await page.evaluate(() => mockMemory({ text: "Has a boat", author: "bot", source: "GROK", evidence: "my boat", confirmed: false }) && mockEmit("changed"));
  await page.click("#profile .proposal >> text=Yes");
  await page.waitForFunction(() => !document.querySelector("#profile .proposal"));
});

await test("a new routine saves its schedule, runs now, and shows its run here and in the chat", async (page) => {
  await tab(page, "Routines");
  await page.waitForSelector("text=No routines yet");
  await page.click("text=New routine…");
  assert.equal(await page.textContent("#routine-title"), "New routine for Nova");
  await page.click("#routine >> text=Save");
  assert.equal(await page.textContent("#routine-error"), "Type a name");
  await page.fill("#routine-name", "Morning plan");
  await page.fill("#routine-instruction", "Read my calendar and list what needs me today");
  assert.match(await page.textContent("#routine-text"), /^Weekdays at 0?8:00/);
  await page.fill("#routine-when [type=time]", "07:30");
  assert.match(await page.textContent("#routine-text"), /^Weekdays at 0?7:30/);
  await shot(page, "routine-editor");
  await page.click("#routine >> text=Save");
  await page.waitForSelector(".item >> text=Morning plan");
  const [{ routine }] = await invoked(page, "save_routine");
  assert.deepEqual(routine, { id: 0, bot: "NOVA", name: "Morning plan", instruction: "Read my calendar and list what needs me today", steps: "", schedule: "30 7 * * mon-fri", on: true, kind: "routine", url: "", level: "notice", at: "", quiet: true });
  assert.match(await page.textContent(".item"), /Next run: (Today|Tomorrow)/);
  await page.click("[aria-label='Run Morning plan now']");
  await page.waitForSelector(".runs >> text=You started it");
  assert.equal(await page.textContent(".routine-line"), "Routine: Morning plan");
  assert.equal(await page.locator(".bubble.you >> text=Read my calendar").count(), 0, "the person did not say this");
  await page.evaluate(() => mockReply("NOVA", "Two meetings, and a call with Sam."));
  await page.waitForSelector(".run-status >> text=Done");
  assert.match(await page.textContent(".runs li"), /Two meetings, and a call with Sam/);
  await page.mouse.move(0, 0);
  await shot(page, "routines");
  await page.click(".runs >> text=Open in chat");
  await page.waitForSelector(".turn.found .routine-line");
  await page.locator(".item .switch").click();
  await page.waitForSelector(".item >> text=Paused");
});

await test("a failed run shows the steps that ran before it runs again", async (page) => {
  await page.evaluate(() => {
    __TAURI__.core.invoke("save_routine", { routine: { id: 0, bot: "NOVA", name: "Backup", instruction: "Copy my notes", schedule: "0 */6 * * *", on: true } })
      .then((id) => __TAURI__.core.invoke("run_routine", { id }));
  });
  await tab(page, "Routines");
  await page.waitForSelector("text=Every 6 hours");
  await page.evaluate(() => { mockTool("NOVA", { name: "Shell", input: "cp notes backup", status: "done" }); mockFail("NOVA", "The disk is full"); });
  await page.click("[aria-label='Runs of Backup']");
  await page.waitForSelector(".run-status.no >> text=Failed");
  await page.click(".runs >> text=Try again");
  await page.waitForSelector("#confirm[open]");
  assert.equal(await page.textContent("#confirm-text"), "Already done: Command (cp notes backup).");
  await shot(page, "routine-again");
  await page.click("#confirm-ok");
  await page.waitForFunction(() => document.querySelectorAll(".runs li").length === 2);
  await page.click("[aria-label='Delete Backup']");
  await page.click("#confirm-ok");
  await page.waitForSelector("text=No routines yet");
  assert.equal(await page.locator(".routine-line").first().textContent(), "Routine");
});

await test("the routine editor reads common cron lines, and Custom takes the rest", async (page) => {
  const plans = [["0 8 * * mon-fri", "weekdays", /^Weekdays at/], ["5 9 * * 1,3,5", "days", /^Mon, Wed, Fri at/], ["0 10 * * sat,sun", "days", /^Weekends at/],
    ["0 10 * * 7", "days", /^Every Sunday at/], ["15 * * * *", "hour", /^Every hour, 15 min/], ["0 6 1 * *", "month", /^Day 1 of each month at/], ["0 0 * * *", "day", /^Every day at/],
    ["*/20 * * * *", "custom", /^Every 20 minutes/], ["0 8 1 jan mon", "custom", /^Custom schedule: 0 8 1 jan mon/]];
  for (const [line, kind, words] of plans) {
    await page.evaluate((schedule) => openRoutine({ id: 9, bot: "NOVA", name: "A", instruction: "B", schedule, on: true }), line);
    assert.equal(await page.inputValue("[aria-label='How often']"), kind, line);
    assert.match(await page.textContent("#routine-text"), words);
    await page.click("#routine-cancel");
  }
  await tab(page, "Routines");
  await page.click("text=New routine…");
  await page.fill("#routine-name", "Standup");
  await page.fill("#routine-instruction", "Ask me for my news");
  await page.selectOption("[aria-label='How often']", "days");
  for (const day of ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday"]) await page.getByLabel(day).uncheck({ force: true });
  await page.click("#routine >> text=Save");
  assert.equal(await page.textContent("#routine-error"), "Choose one day or more");
  await page.getByLabel("Tuesday").focus();
  await page.keyboard.press("Space");
  await page.getByLabel("Sunday").check({ force: true });
  await shot(page, "routine-days");
  await page.selectOption("[aria-label='How often']", "custom");
  assert.equal(await page.inputValue("[aria-label=Schedule]"), "0 8 * * tue,sun");
  await page.fill("[aria-label=Schedule]", "0 8");
  await page.click("#routine >> text=Save");
  await page.waitForFunction(() => /A schedule has 5 fields/.test(document.getElementById("routine-error").textContent));
  await page.fill("[aria-label=Schedule]", "0 8 * jan tue");
  await page.click("#routine >> text=Save");
  await page.waitForSelector(".item >> text=Custom schedule: 0 8 * jan tue");
});

await test("Privacy has a switch for learning, with its cost and its limit", async (page) => {
  await page.keyboard.press(`${mod}+,`);
  await page.click("#settings-nav >> text=Privacy");
  const line = page.locator(".setting:has-text('Learn about you')");
  assert.match(await line.textContent(), /your own messages only.*a little of your agent's plan/);
  await shot(page, "learn");
  await line.locator("input").click();
  await page.waitForFunction(() => mockSettings().learn_memories === false);
});

// The new tabs in the dark, in the narrowest panel, with all the mascot colors.
const inTheDark = async (page) => {
  await page.evaluate(() => {
    const state = mockState();
    const names = ["Ada", "Bo", "Cleo", "Dot", "Echo", "Fizz", "Gus", "Hal", "Ivy", "Juno", "Kiwi", "Luna", "Milo", "Otto", "Pia", "Wren"];
    state.bots.push(...names.map((name, index) => ({ ...state.bots[1], id: name, name, color: state.colors[index][0], pinned: index < 3 })));
    mockMemory({ text: "Prefers short answers with the result first", author: "learned", source: "GROK", evidence: "keep it short" });
    mockMemory({ text: "Has a dog", author: "bot", source: "NOVA", evidence: "my dog Rex", confirmed: false });
    localStorage.setItem("details-width", "280");
    mockEmit("changed");
  });
  await tab(page, "Memories");
  await page.waitForSelector(".proposal");
  await page.evaluate(() => choose("details", 280));
  assert.ok(await page.$eval(".tabs", (bar) => bar.scrollWidth <= bar.clientWidth), "the tabs fit the narrowest panel");
  await shot(page, `crew-${page.viewportSize().width}-dark`);
};
inTheDark.size = { width: 1180, height: 860 };
inTheDark.scheme = "dark";
await test("the new tabs fit a narrow panel, and every mascot color shows in the dark", inTheDark);

// A crew with a third bot, one group, and one channel.
const withChats = (page) => page.evaluate(() => {
  const state = mockState();
  state.bots.push({ ...state.bots[1], id: "REX", name: "Rex", color: "moss", role: "Finds flights and hotels" });
  Object.assign(state.bots[1], { role: "Checks facts" });
  window.trip = mockChat({ name: "Trip", purpose: "Plan the summer trip to Lisbon", bots: ["NOVA", "REX", "GROK"] });
  window.taxes = mockChat({ kind: "channel", name: "Taxes", icon: "🧾", bots: ["GROK"] });
});
const openChat = async (page, name) => {
  await page.click(`nav .row:has(.name:text-is("${name}"))`);
  await page.waitForFunction((text) => document.getElementById("title").textContent.endsWith(text), name);
};
const navNames = (page) => page.$$eval("nav .name", (nodes) => nodes.map((node) => node.textContent));

await test("the plus button makes a group: the sheet checks it, and the new chat opens", async (page) => {
  await page.focus("#side-add");
  await page.keyboard.press("Enter");
  assert.deepEqual(await page.$$eval("#bot-menu [role=menuitem]", (n) => n.map((x) => x.textContent)), ["New bot…", "New group…", "New channel…", "Import a bot…"]);
  await page.keyboard.press("Escape");
  assert.equal(await focused(page), "side-add", "Escape gives the focus back");
  await page.keyboard.press("Enter");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await page.waitForSelector("#chat-sheet[open]");
  assert.equal(await focused(page), "chat-name");
  const error = () => page.textContent("#chat-error");
  await page.click("#chat-submit");
  assert.equal(await error(), "Type a name");
  await page.fill("#chat-name", "Nova");
  await page.click("#chat-submit");
  assert.equal(await error(), "Choose two bots or more");
  assert.equal(await page.isVisible("#chat-lead"), false, "one bot or none has no lead to choose");
  await page.check("#chat-bots .pick:has-text('Nova') input");
  await page.check("#chat-bots .pick:has-text('Grok') input");
  await page.fill("#chat-icon", "abc");
  await page.click("#chat-submit");
  assert.equal(await error(), "Use one emoji for the icon");
  await page.click("[aria-label='Icon ✈️']");
  await page.click("#chat-submit");
  await page.waitForFunction(() => document.getElementById("chat-error").textContent === "A bot already uses the name Nova");
  await page.fill("#chat-name", "Trip");
  assert.equal(await page.isVisible("#chat-error"), false, "typing clears the error");
  await page.fill("#chat-purpose", "Plan the summer trip");
  await page.selectOption("#chat-lead select", { label: "Grok" });
  await shot(page, "group-sheet");
  await page.click("#chat-submit");
  await page.waitForFunction(() => document.getElementById("title").textContent.endsWith("Trip"));
  const saved = (await invoked(page, "save_chat")).at(-1).chat;
  assert.deepEqual(saved, { id: "", kind: "group", name: "Trip", icon: "✈️", purpose: "Plan the summer trip", bots: ["GROK", "NOVA"] });
  assert.equal(await focused(page), "prompt");
  assert.deepEqual(await navNames(page), ["Nova", "Grok", "Trip"]);
  assert.match(await page.textContent(".empty"), /Plan the summer trip/);
  assert.equal(await page.getAttribute("#prompt", "placeholder"), "Message Trip. With no @name, it goes to Grok.");
});

await test("a new channel starts with the open bot, and its first reply comes with no prompt", async (page) => {
  await page.click("nav button:has-text('Grok')");
  await page.click("#side-add");
  await page.click("#bot-menu >> text=New channel…");
  assert.deepEqual(await page.$$eval("#chat-bots input:checked", (n) => n.map((x) => x.dataset.key)), ["in-GROK"]);
  await page.fill("#chat-name", "Taxes 2026");
  await page.click("#chat-submit");
  await page.waitForSelector(".reply.waiting");
  assert.equal(await page.locator(".bubble.you").count(), 0);
  await page.evaluate(() => mockReply(mockState().page, "Hello. Which year do we start with?"));
  await page.waitForSelector(".speaker >> text=Grok");
  assert.equal(await page.locator(".bubble.you").count(), 0, "the person said nothing yet");
  assert.match(await page.textContent("[data-group=wake]"), /A wake name has 2 to 20 English letters and spaces/);
  assert.equal(await page.getAttribute("#prompt", "placeholder"), "Message Taxes 2026. It goes to Grok.");
});

const groupChat = async (page) => {
  await withChats(page);
  await openChat(page, "Trip");
  await page.evaluate(() => {
    const at = Math.floor(Date.now() / 1000) - 600;
    mockState().history[trip] = [
      { time: at, prompt: "Which week is best for Lisbon?", answer: "The first week of June. It is warm, and the prices are still low.", bot: "NOVA", answered: at + 9 },
      { time: at + 60, prompt: "@Rex @Grok check the flights", answer: "Two flights leave on 3 June. The cheaper one is **$412**.", bot: "REX", answered: at + 74, calls: [
        { id: "c1", name: "create_page", input: JSON.stringify({ title: "Flights to Lisbon", kind: "doc", body: "# Flights" }), output: "Made page 90. The person can read it in Pages.", status: "done", who: "" }] },
      { time: at + 60, prompt: "@Rex @Grok check the flights", answer: "The bag costs $35 more on the cheap one.", bot: "GROK", answered: at + 80 },
      { time: at + 120, prompt: "Compare the total price with one bag for both flights", answer: "With one bag: $447 and $468.", bot: "REX", origin: "bot:NOVA", answered: at + 131 },
      { time: at + 140, prompt: "", answer: "Trip has a new bot", bot: "NOVA", status: "note", origin: "note", answered: at + 140 }];
    mockEmit("changed");
  });
  await page.waitForSelector(".asked-line");
};

await test("a group shows who wrote each reply, one prompt for two bots, and the work that a bot gave to another", async (page) => {
  await groupChat(page);
  assert.deepEqual(await page.$$eval(".speaker .name", (n) => n.map((x) => x.textContent)), ["Nova", "Rex", "Grok", "Rex"]);
  assert.deepEqual(await page.$$eval(".bubble.you", (n) => n.map((x) => x.textContent)), ["Which week is best for Lisbon?", "@Rex @Grok check the flights"]);
  assert.equal(await page.textContent(".asked-line"), "Nova asked Rex: Compare the total price with one bag for both flights");
  assert.equal(await page.textContent(".note-line"), "Trip has a new bot");
  assert.match(await page.textContent(".call-name"), /Make a page/);
  assert.equal(await page.textContent("nav .row:has-text('Trip') .preview"), "Rex: With one bag: $447 and $468.");
  assert.equal(await page.locator("nav .row:has-text('Trip') .avatar.stack .avatar").count(), 2);
  await shot(page, "group");
  await page.evaluate(() => mockPage({ id: 90, bot: "REX", title: "Flights to Lisbon", body: "# Flights\n\nTwo flights on 3 June" }));
  await page.click(".open-page");
  await page.waitForSelector("#screen .page-body >> text=Two flights on 3 June");
  assert.equal(await page.textContent("#screen h1"), "Flights to Lisbon");
  await page.click("#back");
  await page.waitForSelector(".asked-line");
});

const groupDark = async (page) => { await groupChat(page); await shot(page, "group-dark"); };
groupDark.size = { width: 1180, height: 720 };
groupDark.scheme = "dark";
await test("a group shows in the dark theme", groupDark);

await test("@ shows the bots of the group, by keyboard and by mouse", async (page) => {
  await withChats(page);
  await openChat(page, "Trip");
  const names = () => page.$$eval("#suggest li .label", (n) => n.map((x) => x.textContent));
  await page.click("#prompt");
  await page.keyboard.type("Hi @");
  assert.deepEqual(await names(), ["Nova", "Rex", "Grok"]);
  assert.equal(await page.getAttribute("#prompt", "aria-activedescendant"), "suggest-0");
  await shot(page, "mentions");
  await page.keyboard.press("ArrowDown");
  assert.equal(await page.textContent("#suggest [aria-selected=true] .label"), "Rex");
  await page.keyboard.press("Enter");
  assert.equal(await page.inputValue("#prompt"), "Hi @Rex ");
  assert.equal(await page.isVisible("#suggest"), false);
  assert.equal((await invoked(page, "send_prompt")).length, 0, "Enter picks and does not send");
  await page.keyboard.type("and @g");
  assert.deepEqual(await names(), ["Grok"]);
  await page.click("#suggest li");
  assert.equal(await page.inputValue("#prompt"), "Hi @Rex and @Grok ");
  assert.equal(await focused(page), "prompt");
  await page.keyboard.type("@");
  await page.keyboard.press("Escape");
  assert.equal(await page.isVisible("#suggest"), false);
  await page.keyboard.type("n");
  assert.equal(await page.isVisible("#suggest"), false, "Escape closes the list for this word");
  await page.keyboard.press("Backspace");
  await page.keyboard.press("Backspace");
  await page.keyboard.type("look at a@b.c");
  assert.equal(await page.isVisible("#suggest"), false, "an email address is no mention");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.querySelectorAll(".speaker").length === 2);
  assert.deepEqual(await page.$$eval(".speaker .name", (n) => n.map((x) => x.textContent)), ["Rex", "Grok"]);
  assert.equal(await page.locator(".bubble.you").count(), 1);
  assert.equal(await page.getAttribute("#prompt", "placeholder"), "Add a message. With no @name, it goes to Nova.");
});

await test("an answer to a question of another bot names that bot, and Try again starts its turn", async (page) => {
  await withChats(page);
  await openChat(page, "Trip");
  await page.evaluate(() => mockReply(trip, "Which day?\n\nA) 3 June\nB) 4 June", ["3 June", "4 June"], { bot: "REX" }));
  await page.click(".answer:has-text('4 June')");
  assert.deepEqual((await invoked(page, "send_prompt")).at(-1), { bot: await page.evaluate(() => trip), text: "@Rex 4 June" });
  await page.evaluate(() => mockFail(trip, "The agent stopped"));
  await page.click(".turn-error >> text=Try again");
  await page.waitForFunction(() => calls.some(([cmd]) => cmd === "retry"));
  await page.waitForSelector(".speaker >> nth=2");
});

await test("the details of a group open its bots, its work, and its sheet, and teach its wake name", async (page) => {
  await withChats(page);
  await page.evaluate(() => { mockTask({ title: "Book the hotel", chat: trip, state: "working" }); mockPage({ title: "Packing list", bot: "REX" }); mockPage({ title: "Recipes", bot: null }); });
  await openChat(page, "Trip");
  await page.waitForSelector("#profile >> text=Book the hotel");
  assert.deepEqual(await page.$$eval("#profile .line-button .label", (n) => n.map((x) => x.textContent)), ["Nova", "Rex", "Grok", "Book the hotel", "Packing list"]);
  assert.match(await page.textContent("#profile .line-button"), /Lead/);
  await shot(page, "group-details");
  await page.click(".card.wake button");
  await page.waitForSelector("#teach[open]");
  await page.click("#teach-start");
  await page.waitForFunction(() => document.getElementById("teach-start").textContent === "Done");
  assert.deepEqual((await invoked(page, "teach_wake_name"))[0], { bot: await page.evaluate(() => trip), name: "Trip" });
  await page.click("#teach-start");
  await page.waitForFunction(() => /Taught/.test(document.querySelector("[data-group=wake]").textContent));
  await page.click("[aria-label='Edit Trip']");
  assert.equal(await page.textContent("#chat-about"), "With a new name, teach the wake name again.");
  await page.fill("#chat-name", "Holiday");
  await page.uncheck("#chat-bots .pick:has-text('Nova') input");
  await page.press("#chat-name", "Enter");
  await page.waitForFunction(() => document.getElementById("title").textContent.endsWith("Holiday"));
  const { chat } = (await invoked(page, "save_chat"))[0];
  assert.deepEqual(chat.bots, ["REX", "GROK"]);
  assert.equal(await page.textContent("#profile [data-group=wake] summary").then((text) => /Not ready/.test(text)), true);
  await page.click("#profile .line-button:has-text('Rex')");
  assert.equal(await title(page), "Rex");
});

await test("archive moves a chat to a closed part of the sidebar, and delete asks first", async (page) => {
  await withChats(page);
  await openChat(page, "Taxes");
  await page.click("#profile >> text=Archive");
  await page.waitForSelector("#profile >> text=Archived channel");
  assert.deepEqual(await navNames(page), ["Nova", "Grok", "Rex", "Trip"]);
  await page.click("nav .section-head:has-text('Archived')");
  assert.deepEqual(await navNames(page), ["Nova", "Grok", "Rex", "Trip", "Taxes"]);
  await page.click("#profile >> text=Bring back");
  await page.waitForFunction(() => !document.querySelector("nav .section-head"));
  await page.click("nav .row:has-text('Trip')", { button: "right" });
  assert.deepEqual(await page.$$eval("#bot-menu [role=menuitem]", (n) => n.map((x) => x.textContent)), ["Edit…", "Teach wake name…", "Archive", "Delete…"]);
  await page.keyboard.press("Escape");
  await page.click("#profile >> text=Delete…");
  assert.match(await page.textContent("#confirm-text"), /The bots, their pages, and the activity log stay/);
  await page.keyboard.press("Escape");
  assert.equal((await invoked(page, "remove_chat")).length, 0);
  await page.click("#profile >> text=Delete…");
  await page.click("#confirm-ok");
  await page.waitForFunction(() => document.getElementById("title").textContent === "Nova");
  assert.deepEqual(await navNames(page), ["Nova", "Grok", "Rex", "Trip"]);
});

const withTasks = async (page) => {
  await withChats(page);
  await page.evaluate(() => {
    const at = Math.floor(Date.now() / 1000);
    mockTask({ title: "Compare three hotels", bot: "REX", chat: trip, state: "needs_input", message: "Is $180 a night too much?", updated: at - 300 });
    mockState().history.GROK = [{ id: 900, time: at - 900, prompt: "Send the VAT form", answer: "", status: "failed", error: "No network" }];
    mockTask({ title: "Fill in the VAT form", bot: "GROK", state: "failed", message: "No network", turn: 900, can_retry: true, updated: at - 900 });
    mockTask({ title: "Sort the photos of May", bot: "NOVA", state: "working", message: "120 of 400 are done", updated: at - 60 });
    mockTask({ title: "Draft the letter to the landlord", bot: "NOVA", state: "review", message: "The draft is in Pages", updated: at - 7200 });
    mockTask({ title: "Book the dentist", bot: "NOVA", state: "resolved", updated: at - 90000 });
    mockState().history.NOVA.push({ time: at, prompt: "Write to Sam", answer: "" });
    mockAsk("NOVA", "To: sam@example.com\nMy card is 4111 1111 1111 1111", { tool: "Mail", title: "Send an email", sensitive: "message", warnings: ["Card number that ends in 1111", "Email address"] });
  });
};

await test("Tasks groups the work by what it needs, and each action works by keyboard", async (page) => {
  await withTasks(page);
  await page.waitForFunction(() => document.getElementById("needs-count").textContent === "2");
  assert.equal(await page.getAttribute("#open-tasks", "aria-label"), "Tasks, 2 need you");
  await page.click("#open-tasks");
  await page.waitForSelector("#screen .task");
  assert.deepEqual(await page.$$eval("#screen h2, #screen .group-title", (n) => n.map((x) => x.textContent)), ["Needs you", "Working", "Ready for review", "Done"]);
  assert.deepEqual(await page.$$eval("#screen .task:not(.group .task) .item-name, #screen .approval-title", (n) => n.map((x) => x.textContent)),
    ["Send an email", "Compare three hotels", "Fill in the VAT form", "Sort the photos of May", "Draft the letter to the landlord"]);
  assert.match(await page.textContent(".task:has-text('Compare three hotels') .task-who"), /Rex in Trip/);
  assert.equal(await page.isVisible("text=Book the dentist"), false, "Done is closed at first");
  assert.equal(await page.isVisible("#prompt"), false);
  assert.equal(await page.getAttribute("#open-tasks", "aria-current"), "page");
  assert.equal(await page.isVisible("#needs-bar"), false);
  await shot(page, "tasks");
  await page.focus("[aria-label='Mark done: Fill in the VAT form']");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.querySelectorAll("#screen .task:not(.group .task)").length === 4);
  assert.ok(await page.evaluate(() => document.activeElement.closest(".task")?.textContent.includes("Sort the photos")), "the focus goes to the next card");
  await page.click("#screen .group summary");
  await page.click("[aria-label='Reopen: Book the dentist']");
  await page.waitForFunction(() => /Ready for review.*Book the dentist/s.test(document.querySelector("#screen").textContent));
  await page.click("#screen .approval >> text=Allow once");
  await page.waitForFunction(() => !document.querySelector("#screen .approval"));
  assert.equal((await invoked(page, "decide_approval"))[0].decision, "once");
  await page.click("[aria-label='Answer in chat: Compare three hotels']");
  await page.waitForFunction(() => document.getElementById("title").textContent.endsWith("Trip"));
  assert.equal(await page.inputValue("#prompt"), "@Rex ");
  assert.equal(await focused(page), "prompt");
  await page.keyboard.type("180 is fine");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.getElementById("needs-count").hidden);
});

await test("Try again on a task shows what ran before it starts", async (page) => {
  await withTasks(page);
  await page.click("#open-tasks");
  await page.click("[aria-label='Try again: Fill in the VAT form']");
  await page.waitForSelector("#confirm[open]");
  assert.equal(await page.textContent("#confirm-title"), "Run “Fill in the VAT form” again?");
  await page.click("#confirm-ok");
  await page.waitForFunction(() => calls.some(([cmd, a]) => cmd === "retry" && a.turn === 900));
  await page.waitForSelector(".task:has-text('Fill in the VAT form') >> text=Mark done");
  assert.equal(await page.locator("[aria-label='Try again: Fill in the VAT form']").count(), 0);
});

await test("the details of a bot open its tasks and pages, and the list filters by bot and chat", async (page) => {
  await withTasks(page);
  await page.waitForFunction(() => /Tasks3/.test(document.querySelector(".work-links").textContent));
  await page.click("[aria-label='Tasks of Nova']");
  await page.waitForSelector("#screen .task");
  assert.equal(await page.$eval("#screen select", (node) => node.selectedOptions[0].textContent), "Nova");
  assert.equal(await page.isVisible("text=Compare three hotels"), false);
  await page.selectOption("#screen select", { label: "Trip" });
  assert.deepEqual(await page.$$eval("#screen .task .item-name", (n) => n.map((x) => x.textContent)), ["Compare three hotels"]);
  await page.selectOption("#screen select", { label: "Taxes" });
  assert.equal(await page.textContent("#screen .empty-name"), "Nothing is open here");
  await page.click("#back");
  assert.equal(await title(page), "Nova");
  assert.equal(await page.isVisible("#prompt"), true);
  await page.click("#forward");
  assert.equal(await page.isVisible("#screen h1"), true);
});

const PAGE_TEXT = "## The plan\n\nThree days, one hotel.\n\n1. Alfama and the castle\n2. Belém and the tower\n3. A day at the beach\n\n> Book the castle before 1 June.";
const withPages = async (page) => {
  await withChats(page);
  return page.evaluate((body) => {
    const at = Math.floor(Date.now() / 1000);
    mockPage({ title: "Landlord letter", bot: "NOVA", body: "Dear Mr. Silva,\n\nthe heating is out again.", updated: at - 90000 });
    mockPage({ title: "Weekly brief", bot: "GROK", kind: "brief", body: "**Two** things need you today.", updated: at - 4000 });
    mockPage({ title: "Old notes", bot: "", body: "", updated: at - 900000 });
    return mockPage({ title: "Lisbon in three days", bot: "REX", kind: "plan", body, updated: at - 60 });
  }, PAGE_TEXT);
};
const openLisbon = async (page) => {
  await page.click("#open-pages");
  await page.click(".page-card:has-text('Lisbon in three days')");
  await page.waitForSelector(".page-body >> text=Three days, one hotel.");
};

await test("Pages finds a page by title and by bot, and shows its Markdown", async (page) => {
  await withPages(page);
  await page.click("#open-pages");
  const cards = () => page.$$eval(".page-card .item-name", (n) => n.map((x) => x.textContent));
  await page.waitForSelector(".page-card");
  assert.deepEqual(await cards(), ["Lisbon in three days", "Weekly brief", "Landlord letter", "Old notes"]);
  assert.match(await page.textContent(".page-card:has-text('Weekly')"), /Two things need you today/, "the preview has no Markdown signs");
  await shot(page, "pages");
  await page.click("#screen input[type=search]");
  await page.keyboard.type("LET");
  assert.deepEqual(await cards(), ["Landlord letter"]);
  await page.evaluate(() => mockEmit("changed"));
  await page.keyboard.type("x");
  assert.equal(await page.textContent("#screen .tab-empty"), "No page matches");
  await page.fill("#screen input[type=search]", "");
  await page.selectOption("#screen select", { label: "Trip" });
  assert.deepEqual(await cards(), ["Lisbon in three days", "Weekly brief", "Landlord letter"]);
  await page.selectOption("#screen select", { label: "Deleted bots" });
  assert.deepEqual(await cards(), ["Old notes"]);
  await page.selectOption("#screen select", { label: "All bots" });
  await page.focus(".page-card");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".page-body h4");
  assert.equal(await page.locator(".page-body ol li").count(), 3);
  assert.match(await page.textContent("#screen .screen-in > .muted"), /^Plan · Rex · .+ · Version 1$/);
  await shot(page, "page");
  await page.click("#screen >> text=Copy");
  await page.waitForFunction(() => calls.some(([cmd, a]) => cmd === "copy_text" && a.text.startsWith("## The plan")));
  await page.keyboard.press("Escape");
  await page.waitForSelector(".page-card");
});

await test("Edit saves a page, Cancel asks before it drops text, and Versions brings an old one back", async (page) => {
  await withPages(page);
  await openLisbon(page);
  await page.click("#screen >> text=Edit");
  assert.equal(await focused(page), "page-text");
  await page.fill("[data-key=page-text]", "Four days");
  await page.evaluate(() => mockEmit("changed"));
  await page.click("#screen >> text=Cancel");
  assert.equal(await page.textContent("#confirm-title"), "Discard your changes?");
  await page.click("#confirm >> text=Cancel");
  assert.equal(await page.inputValue("[data-key=page-text]"), "Four days");
  await openChat(page, "Trip");
  await page.click("#open-pages");
  assert.equal(await page.inputValue("[data-key=page-text]"), "Four days", "the text stays while another chat is open");
  await page.fill("[data-key=page-name]", "Lisbon in four days");
  await page.click("#screen >> text=Save");
  await page.waitForSelector(".page-body >> text=Four days");
  assert.equal(await page.textContent("#screen h1"), "Lisbon in four days");
  assert.equal(await focused(page), "Edit");
  await page.click("#screen >> text=Versions");
  await page.waitForSelector(".versions");
  assert.equal(await page.locator(".versions .line-button").count(), 2);
  await page.click(".versions .line-button:has-text('Lisbon in three days')");
  await page.waitForSelector("text=This is version 1. The page has a newer one.");
  assert.match(await page.textContent(".page-body"), /Three days, one hotel/);
  await shot(page, "page-versions");
  await page.click("#screen >> text=Restore");
  await page.waitForFunction(() => /Version 3$/.test(document.querySelector("#screen .screen-in > .muted")?.textContent));
  assert.equal(await page.textContent("#screen h1"), "Lisbon in three days");
  await page.click("#screen >> text=Delete…");
  await page.click("#confirm-ok");
  await page.waitForSelector(".page-card");
  assert.equal(await page.locator(".page-card").count(), 3);
});

await test("a page that the bot changed while the person wrote keeps the person's text", async (page) => {
  const id = await withPages(page);
  await openLisbon(page);
  await page.click("#screen >> text=Edit");
  await page.fill("[data-key=page-text]", "My text");
  await page.evaluate((page) => mockPageChange(page, "Lisbon in three days", "The text of Rex"), id);
  await page.click("#screen >> text=Save");
  await page.waitForSelector("text=This page changed while you wrote. Your text is still here.");
  assert.equal(await page.inputValue("[data-key=page-text]"), "My text");
  assert.equal(await focused(page), "Show the new version");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".page-body >> text=The text of Rex");
  assert.equal(await page.inputValue("[data-key=page-text]"), "My text");
  await shot(page, "page-conflict");
  await page.click("#screen >> text=Save");
  await page.waitForSelector(".page-body >> text=My text");
  assert.deepEqual((await invoked(page, "save_page")).map(({ revision }) => revision), [1, 2]);
});

await test("an empty crew has nothing in Tasks and Pages, and says what comes there", async (page) => {
  await page.click("#open-tasks");
  await page.waitForSelector("#screen .empty-name >> text=Nothing is open");
  await page.click("#open-pages");
  await page.waitForSelector("#screen >> text=No pages yet.");
  await page.keyboard.press(`${mod}+1`);
  assert.equal(await title(page), "Nova");
  assert.equal(await page.isVisible("#prompt"), true);
});

await test("Settings makes, edits, turns off, and deletes a skill", async (page) => {
  await page.evaluate(() => mockSkill({ name: "from-disk", description: "A file that you put in the folder", on: false }));
  await openPane(page, "Skills");
  await page.waitForSelector(".skill");
  assert.match(await page.textContent(".skill"), /\/from-disk.*Off, so no bot can run it/);
  await page.click("[data-key=new-skill]");
  await page.waitForSelector("#skill[open]");
  await page.click("#skill >> text=Save");
  assert.equal(await page.textContent("#skill-error"), "Type a name");
  await page.fill("#skill-name", "Weekly Report");
  await page.fill("#skill-description", "My report for Friday");
  await page.fill("#skill-instructions", "List what I did this week");
  await page.selectOption("#skill-who select", { label: "Only these bots" });
  await page.click("#skill >> text=Save");
  assert.equal(await page.textContent("#skill-error"), "Choose one bot or more");
  await page.check("#skill-bots .pick:has-text('Nova') input");
  await shot(page, "skill-sheet");
  await page.click("#skill >> text=Save");
  await page.waitForSelector(".skill:has-text('/weekly-report')");
  assert.deepEqual((await invoked(page, "save_skill"))[0].skill, { name: "weekly-report", description: "My report for Friday", instructions: "List what I did this week", bots: ["NOVA"], on: true });
  await shot(page, "skills");
  await page.click("[aria-label='Turn on from-disk']");
  await page.waitForFunction(() => /\/from-disk.*All bots/.test(document.querySelector(".skill").textContent));
  await page.click("[aria-label='Edit weekly-report']");
  await page.fill("#skill-name", "from-disk");
  await page.click("#skill >> text=Save");
  assert.equal(await page.textContent("#skill-error"), "You already have the skill from-disk");
  await page.click("#skill-cancel");
  await page.click("[aria-label='Delete from-disk']");
  await page.click("#confirm-ok");
  await page.waitForFunction(() => document.querySelectorAll(".skill").length === 1);
});

await test("/ shows the skills that the bot can run, and Tab puts one in the box", async (page) => {
  await page.evaluate(() => {
    mockSkill({ name: "weekly-report", description: "My report for Friday" });
    mockSkill({ name: "watch-list", description: "Only Grok", bots: ["GROK"] });
    mockSkill({ name: "plan-day", description: "Plan the day around my calendar" });
    mockSkill({ name: "off-one", on: false });
  });
  await page.click("#prompt");
  await page.keyboard.type("/");
  await page.waitForSelector("#suggest li");
  assert.deepEqual(await page.$$eval("#suggest .label", (n) => n.map((x) => x.textContent)), ["plan-day", "weekly-report", "btw"]);
  await shot(page, "skills-in-chat");
  await page.keyboard.type("w");
  await page.keyboard.press("Tab");
  assert.equal(await page.inputValue("#prompt"), "/weekly-report ");
  await page.keyboard.type("in short");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".bubble.you >> text=/weekly-report in short");
  await page.fill("#prompt", "/off-one");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.getElementById("toast").textContent.includes("The skill off-one is off"));
  assert.equal(await page.inputValue("#prompt"), "/off-one");
});

await test("/ with no skills opens the Skills settings", async (page) => {
  await page.click("#prompt");
  await page.keyboard.type("/");
  await page.waitForSelector("#suggest >> text=No skills for this chat yet");
  assert.deepEqual(await page.$$eval("#suggest .label", (n) => n.map((x) => x.textContent)), ["btw", "No skills for this chat yet"]);
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await page.waitForSelector("#settings[open]");
  assert.equal(await page.textContent("#settings-title"), "Skills");
});

await test("the routine sheet makes a morning brief and a page tracker, and a tracker card shows its problem", async (page) => {
  await tab(page, "Routines");
  await page.click("text=New routine…");
  await page.selectOption("#routine-kind select", { label: "Morning brief" });
  assert.equal(await page.inputValue("#routine-name"), "Morning brief");
  assert.equal(await page.isVisible("#routine-url"), false);
  await page.click("#routine >> text=Save");
  await page.waitForSelector(".item >> text=Morning brief");
  const [{ routine: brief }] = await invoked(page, "save_routine");
  assert.deepEqual([brief.kind, brief.instruction, brief.schedule], ["brief", "", "0 8 * * mon-fri"]);
  await page.click("text=New routine…");
  await page.selectOption("#routine-kind select", { label: "Page tracker" });
  await page.fill("#routine-name", "Flight price");
  await page.click("#routine >> text=Save");
  assert.equal(await page.textContent("#routine-error"), "Type the address of the page");
  await page.fill("#routine-url", "example.com/flights");
  await page.fill("#routine-instruction", "The price is under $400");
  await page.selectOption("#routine-level select", { label: "Say it aloud" });
  assert.match(await page.textContent("#routine-text"), /hour/i);
  await shot(page, "tracker-sheet");
  await page.click("#routine >> text=Save");
  await page.waitForSelector(".item >> text=Flight price");
  const { routine } = (await invoked(page, "save_routine")).at(-1);
  assert.deepEqual([routine.kind, routine.url, routine.level], ["tracker", "https://example.com/flights", "urgent"]);
  await page.evaluate(async (id) => {
    await __TAURI__.core.invoke("save_routine", { routine: { ...(await __TAURI__.core.invoke("list_routines", { bot: "NOVA" })).at(-1), problem: "curl: (6) Could not resolve host: example.com" } });
    mockReply("NOVA", "", [], { origin: `routine:${id}`, status: "quiet" });
  }, await page.evaluate(async () => (await __TAURI__.core.invoke("list_routines", { bot: "NOVA" })).at(-1).id));
  await page.waitForSelector(".item .problem");
  assert.match(await page.textContent(".item .problem"), /The last check failed. Crewdy cannot find this web site/);
  await page.click("[aria-label='Runs of Flight price']");
  await page.waitForSelector(".run-status >> text=Nothing to report");
  await shot(page, "tracker-card");
  await page.click("[aria-label='Edit Flight price']");
  assert.equal(await page.textContent("#routine-title"), "Edit page tracker");
  assert.equal(await page.isVisible("#routine-kind"), false);
  assert.equal(await page.inputValue("#routine-url"), "https://example.com/flights");
});

await test("quiet hours, spoken messages, and the switch of a bot", async (page) => {
  await openPane(page, "Notices");
  await page.click("#settings >> text=Quiet hours");
  await page.waitForSelector("[aria-label='Quiet hours start']");
  assert.deepEqual(await page.evaluate(() => [mockSettings().quiet_from, mockSettings().quiet_to]), ["22:00", "07:00"]);
  await page.fill("[aria-label='Quiet hours end']", "08:30");
  await page.waitForFunction(() => mockSettings().quiet_to === "08:30");
  await page.selectOption("[aria-label='Spoken messages an hour']", "3");
  await page.waitForFunction(() => mockSettings().spoken_per_hour === 3);
  await shot(page, "notices-settings");
  await page.click("#settings >> text=Quiet hours");
  await page.waitForFunction(() => mockSettings().quiet_from === "" && mockSettings().quiet_to === "");
  await page.click("#settings-done");
  await page.click("[data-group=notices] summary");
  await page.click("text=Urgent messages can break quiet hours");
  await page.waitForFunction(() => /Can break quiet hours/.test(document.querySelector("[data-group=notices] summary").textContent));
  assert.deepEqual(await invoked(page, "set_breaks_quiet"), [{ bot: "NOVA", on: true }]);
});

await test("an approval shows private details, and a tracker shows its schedule in words", async (page) => {
  await page.evaluate(() => {
    mockState().history.NOVA.push({ time: Math.floor(Date.now() / 1000), prompt: "Write to Sam", answer: "" });
    mockAsk("NOVA", "To: sam@example.com\nMy card is 4111 1111 1111 1111", { tool: "Mail", title: "Send an email", sensitive: "message", warnings: ["Card number that ends in 1111", "Phone number"] });
  });
  await page.waitForSelector(".approval-warnings");
  assert.deepEqual(await page.$$eval(".approval-warnings li", (n) => n.map((x) => x.textContent)), ["Card number that ends in 1111", "Phone number"]);
  const [warning, buttons] = await Promise.all([".approval-warnings", ".approval .buttons"].map((s) => page.locator(s).boundingBox()));
  assert.ok(warning.y + warning.height <= buttons.y, "the warning is above the buttons");
  await shot(page, "warnings");
  await page.click(".approval >> text=Refuse");
  await page.waitForFunction(() => !document.querySelector(".approval"));
  await page.evaluate(() => mockAsk("NOVA", "Name: Flight price\nWhen: 0 9 * * *\nPage: https://example.com", { tool: "create_tracker", title: "Watch a page" }));
  await page.waitForFunction(() => /When: Every day at 0?9:00/.test(document.querySelector(".approval-detail")?.textContent));
});

await test("a memory from a group names the group", async (page) => {
  await withChats(page);
  await page.evaluate(() => { mockMemory({ text: "Likes a window seat", bot: "REX", author: "learned", source: trip, evidence: "I like the window" }); mockEmit("changed"); });
  await page.click("nav button:has-text('Rex')");
  await tab(page, "Memories");
  await page.waitForSelector("#profile >> text=Learned in Trip");
});

// Tasks, Pages, and a group in a narrow window, where the details panel is closed.
const narrow = async (page) => {
  await withTasks(page);
  await openChat(page, "Trip");
  await page.evaluate(() => { mockReply(trip, "The first week of June is best.", [], { bot: "REX" }); mockPage({ title: "Lisbon in three days with a very long title that needs more than one line", bot: "REX", body: "One" }); });
  await page.waitForSelector(".speaker");
  await shot(page, "narrow-group");
  await page.click("#open-tasks");
  await page.waitForSelector("#screen .task");
  assert.ok(await page.$eval("#screen", (box) => box.scrollWidth <= box.clientWidth), "Tasks fits");
  await shot(page, "narrow-tasks");
  await page.click("#open-pages");
  await page.click(".page-card");
  await page.waitForSelector(".page-body");
  assert.ok(await page.$eval("#screen", (box) => box.scrollWidth <= box.clientWidth), "a page fits");
  await shot(page, "narrow-page");
};
narrow.size = { width: 760, height: 640 };
narrow.scheme = "dark";
await test("the new screens fit a window of 760 px", narrow);

const railScreens = async (page) => {
  await withTasks(page);
  await page.click("#sidebar-toggle");
  await page.waitForSelector("body.sidebar-rail");
  assert.equal(await page.isVisible("#open-tasks .label"), false);
  assert.equal(await page.isVisible("#needs-count"), true);
  await shot(page, "rail");
  await page.click("#open-pages");
  await page.waitForSelector("#screen h1");
};
railScreens.size = { width: 1180, height: 720 };
await test("the rail keeps Tasks and Pages as icons", railScreens);
