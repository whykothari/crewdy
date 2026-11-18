// Tests the Crewdy page in a real browser with a fake Tauri bridge.
// Run: ./scripts/test-ui.sh. Set SHOTS to a folder to keep screenshots.
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";
import assert from "node:assert/strict";

// scripts/test-ui.sh puts the npx copy of Playwright on NODE_PATH, which only require reads.
const require = createRequire(import.meta.url);
const playwright = require("playwright");
const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "../..");
const page_url = pathToFileURL(path.join(root, "Resources/ui/index.html")).href;
const mock = readFileSync(path.join(here, "mock.js"), "utf8");
const shots = process.env.SHOTS;
const engine = process.argv[2] ?? "chromium";
const shot = (page, name) => shots && page.screenshot({ path: path.join(shots, `${engine}-${name}.png`) });

const browser = await playwright[engine].launch();
const results = [];

async function open(size = { width: 1180, height: 720 }, scheme = "light") {
  const context = await browser.newContext({ viewport: size, colorScheme: scheme });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(String(error)));
  page.on("console", (message) => { if (message.type() === "error") errors.push(message.text()); });
  await page.addInitScript(mock);
  await page.goto(page_url);
  await page.waitForSelector("#assistants button");
  return { context, page, errors };
}

const width = (page, selector) => page.$eval(selector, (node) => Math.round(node.getBoundingClientRect().width));
const title = (page) => page.$eval("#title", (node) => node.textContent.slice(1));
const edge = async (page, id) => {
  const box = await page.locator(`#${id}`).boundingBox();
  return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
};
async function drag(page, id, toX) {
  const from = await edge(page, id);
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move(toX, from.y, { steps: 12 });
  await page.mouse.up();
}

async function test(name, body) {
  const session = await open(...(body.size ? [body.size, body.scheme] : []));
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
  assert.equal(await page.isVisible("#account"), true);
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

await test("the corner menu shows the crew size and works by keyboard", async (page) => {
  assert.equal(await page.isVisible("#account-menu"), false);
  await page.click("#account");
  assert.equal(await page.isVisible("#account-menu"), true);
  assert.equal(await page.getAttribute("#account", "aria-expanded"), "true");
  const [menu, button] = await Promise.all(["#account-menu", "#account"].map((s) => page.locator(s).boundingBox()));
  assert.ok(menu.y + menu.height <= button.y, "the menu opens above the button");
  const shown = () => page.$$eval("#account-menu [role=menuitem]", (nodes) => nodes.filter((node) => !node.hidden).map((node) => node.textContent));
  assert.deepEqual(await shown(), ["Add Bot…", "Sync Bots…", "Support›", "Settings…⌘,", "Log In…", "Sign Up…", "Quit Crewdy⌘Q"]);
  assert.equal(await page.textContent("#menu-name"), "Not logged in");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  assert.equal(await page.evaluate(() => document.activeElement.id), "support-item");
  await page.keyboard.press("ArrowRight");
  assert.equal(await page.isVisible("#support-menu"), true);
  assert.deepEqual(await page.$$eval("#support-menu [role=menuitem]", (nodes) => nodes.map((node) => node.textContent)),
    ["Help Center", "Keyboard Shortcuts⌘/", "Setup Checklist", "Send Feedback", "About Crewdy"]);
  const [support, item] = await Promise.all(["#support-menu", "#support-item"].map((s) => page.locator(s).boundingBox()));
  assert.ok(support.x >= item.x + item.width, "Support opens to the right");
  await page.keyboard.press("ArrowLeft");
  assert.equal(await page.isVisible("#support-menu"), false);
  assert.equal(await page.evaluate(() => document.activeElement.id), "support-item");
  await page.keyboard.press("Escape");
  assert.equal(await page.isVisible("#account-menu"), false);
  assert.equal(await page.evaluate(() => document.activeElement.id), "account");
  await page.click("#account");
  await page.hover("#support-item");
  await page.click("text=Setup Checklist");
  assert.ok(await page.evaluate(() => calls.some(([cmd]) => cmd === "open_setup")));
  await page.click("#account");
  await page.mouse.click(700, 400);
  assert.equal(await page.isVisible("#account-menu"), false);
});

await test("Add Bot starts with the provider, then one prompt, then imports many bots", async (page) => {
  await page.click("#account");
  await page.click("text=Add Bot…");
  assert.equal(await page.textContent("#add-title"), "Choose a provider");
  assert.equal(await page.isDisabled("#add-next"), true);
  assert.equal(await page.isDisabled("input[value='Meta Muse']"), true);
  await page.click("#add-body >> text=Grok Bot");
  await page.click("#add-next");
  assert.equal(await page.textContent("#add-title"), "Connect your bots on Grok Bot");
  assert.equal(await page.isDisabled("#add-next"), true);
  await page.click("#add-body >> text=Copy Setup Prompt");
  assert.match(await page.textContent("#add-status"), /each bot that you want on Grok Bot/);
  await page.click("#add-next");
  assert.match(await page.textContent("#add-body"), /Waiting for your bots on Grok Bot/);
  await page.evaluate(() => mockIntro({ bot: "BOTNEW00001", host: "Grok Bot", name: "Rex", picture: null, problem: null }));
  await page.waitForFunction(() => document.getElementById("add-next").textContent === "Import 1");
  assert.match(await page.textContent("#add-body"), /Waiting for more bots on Grok Bot/);
  await page.evaluate(() => mockIntro({ bot: "BOTNEW00002", host: "Grok Bot", name: "Max", picture: null, problem: null }));
  await page.waitForFunction(() => document.getElementById("add-next").textContent === "Import 2");
  await page.click("#add-next");
  await page.waitForSelector("#add-bot", { state: "hidden" });
  assert.equal(await page.$$eval("#assistants button", (nodes) => nodes.length), 4);
});

await test("Add Bot shows the steps for each provider", async (page) => {
  await page.click("#account");
  await page.click("text=Add Bot…");
  await page.click("#add-body >> text=Dot");
  await page.click("#add-next");
  assert.match(await page.textContent("#add-body"), /Add the Crewdy plugin once.*Paste the prompt into each Dot/);
  await page.click("#add-body >> text=Copy Server URL");
  assert.equal(await page.textContent("#add-status"), "Server URL copied");
  assert.equal(await page.isVisible("#add-body >> text=Open ChatGPT"), true);
  await page.click("#add-back");
  await page.click("#add-body >> text=Grok Bot");
  await page.click("#add-next");
  assert.match(await page.textContent("#add-body"), /Keep each routine link/);
  assert.equal(await page.isVisible("#add-body >> text=Copy Server URL"), false);
});

await test("a Grok bot with no routine takes the webhook URL and key in the details panel", async (page) => {
  await page.click("nav .row[data-bot=GROK]");
  await page.waitForSelector(".routine-form");
  await page.fill(".routine-form input[type=url]", "http://wrong");
  await page.fill(".routine-form input[type=password]", "key");
  await page.click(".routine-form >> text=Save Routine");
  await page.waitForFunction(() => /starts with https/.test(document.querySelector(".routine-form .status-line").textContent));
  await page.fill(".routine-form input[type=url]", "https://grok.com/routines/hook");
  await page.click(".routine-form >> text=Save Routine");
  await page.waitForSelector(".routine-form", { state: "detached" });
});

await test("Log In shows the error, then signs in and swaps the menu items", async (page) => {
  await page.click("#account");
  await page.click("text=Log In…");
  assert.equal(await page.textContent("#auth-title"), "Log in to Crewdy");
  await page.fill("#auth-email", "abc@example.com");
  await page.fill("#auth-password", "wrong password");
  await page.click("#auth-submit");
  await page.waitForFunction(() => document.getElementById("auth-status").textContent === "Invalid login credentials");
  await page.fill("#auth-password", "correct horse");
  await page.click("#auth-submit");
  await page.waitForSelector("#sign-in", { state: "hidden" });
  await page.click("#account");
  assert.equal(await page.textContent("#menu-name"), "abc");
  assert.equal(await page.textContent("#menu-email"), "abc@example.com");
  assert.equal(await page.textContent("#account .avatar"), "AB");
  assert.equal(await page.isVisible("#account-menu [data-command=log-out]"), true);
  assert.equal(await page.isVisible("#account-menu [data-command=log-in]"), false);
  await page.click("#account-menu [data-command=log-out]");
  await page.waitForFunction(() => document.getElementById("toast").textContent === "You are logged out");
  await page.click("#account");
  assert.equal(await page.isVisible("#account-menu [data-command=log-in]"), true);
});

await test("Sign Up asks for the email confirmation, and Magic link and Apple sign-in start", async (page) => {
  await page.click("#account");
  await page.click("text=Sign Up…");
  assert.equal(await page.textContent("#auth-submit"), "Sign Up");
  await page.fill("#auth-email", "abc@example.com");
  await page.fill("#auth-password", "long enough");
  await page.click("#auth-submit");
  await page.waitForFunction(() => /confirm your account/.test(document.getElementById("auth-status").textContent));
  await page.click("#auth-link");
  await page.waitForFunction(() => /sent to abc@example.com/.test(document.getElementById("auth-status").textContent));
  await page.click("text=Continue with Apple");
  await page.waitForFunction(() => /in your browser/.test(document.getElementById("auth-status").textContent));
  assert.ok(await page.evaluate(() => calls.some(([cmd, args]) => cmd === "sign_in_with" && args.provider === "apple")));
});

await test("Settings saves each change and Cmd+comma opens it", async (page) => {
  await page.keyboard.press(process.platform === "darwin" ? "Meta+Comma" : "Control+Comma");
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
  await page.click("text=Clear Activity");
  assert.equal(await page.evaluate(() => calls.some(([cmd]) => cmd === "clear_history")), false);
  await page.click("text=Click Again to Clear");
  await page.waitForFunction(() => document.getElementById("settings-status").textContent === "Activity cleared");
  await page.click("#settings-nav >> text=Account");
  assert.match(await page.textContent("#settings-body"), /Log in to keep your bot list/);
  await page.click("#settings-done");
  assert.equal(await page.isVisible("#settings"), false);
});

await test("Keyboard Shortcuts and About open from Support", async (page) => {
  await page.click("#account");
  await page.hover("#support-item");
  await page.click("#support-menu >> text=Keyboard Shortcuts");
  assert.deepEqual(await page.$$eval(".shortcut-column h3", (nodes) => nodes.map((node) => node.textContent)),
    ["Essentials", "Chat", "Voice", "Navigation", "Panels", "Window"]);
  assert.match(await page.textContent("#shortcut-list"), /Add bot/);
  await page.click("#shortcuts .close");
  await page.click("#account");
  await page.hover("#support-item");
  await page.click("#support-menu >> text=About Crewdy");
  await page.waitForFunction(() => document.getElementById("about-version").textContent === "Version 0.2.0");
  assert.ok(await page.$eval(".about .lockup", (node) => node.complete && node.naturalWidth > 0));
});

await test("Sync asks connected bots and imports only the checked new bots", async (page) => {
  await page.click("#account");
  await page.click("text=Sync Bots…");
  await page.waitForFunction(() => document.getElementById("sync-status").textContent.startsWith("Asked"));
  assert.match(await page.textContent("#sync-list"), /No new bots yet/);
  assert.equal(await page.textContent("#sync-import"), "Done");
  await page.click("text=Copy Grok Bot prompt");
  assert.match(await page.textContent("#sync-status"), /each bot that you want on Grok Bot/);
  assert.ok(await page.evaluate(() => calls.some(([cmd, args]) => cmd === "copy_join_setup" && args.host === "Grok Bot")));
  await page.evaluate(() => {
    mockIntro({ bot: "BOTLUNA", host: "Dot", name: "Luna", picture: null, problem: null });
    mockIntro({ bot: "BOTTWO", host: "Grok Bot", name: "Grok 2", picture: null, problem: "Use English letters and spaces only" });
  });
  await page.waitForFunction(() => document.querySelectorAll("#sync-list input").length === 2);
  assert.equal(await page.textContent("#sync-import"), "Import 2");
  assert.match(await page.textContent("#sync-list"), /Set an alias after import/);
  await page.uncheck("#sync-list li:nth-child(2) input");
  assert.equal(await page.textContent("#sync-import"), "Import 1");
  await page.click("#sync-import");
  assert.equal(await page.evaluate(() => document.getElementById("sync").open), false);
  const args = await page.evaluate(() => calls.find(([cmd]) => cmd === "import_bots")[1]);
  assert.deepEqual(args, { bots: ["BOTLUNA"] });
  await page.waitForFunction(() => [...document.querySelectorAll("nav .name")].some((node) => node.textContent === "Luna"));
});

await test("the tray menu Sync item opens the Sync sheet", async (page) => {
  await page.evaluate(() => mockEmit("menu", "sync"));
  assert.equal(await page.evaluate(() => document.getElementById("sync").open), true);
});

await test("the details panel has no next step and flags a name that needs an alias", async (page) => {
  assert.equal(await page.$$eval("#profile .section", (nodes) => nodes.some((node) => node.textContent === "Next step")), false);
  await page.evaluate(() => { mockIntro({ bot: "BOTTWO", host: "Grok Bot", name: "Grok 2", picture: null, problem: "Use English letters and spaces only" }); });
  await page.evaluate(() => window.__TAURI__.core.invoke("import_bots", { bots: ["BOTTWO"] }).then(() => mockEmit("changed")));
  await page.click("nav button:has-text('Grok 2')");
  await page.waitForFunction(() => document.querySelector(".who h1")?.textContent === "Grok 2");
  assert.match(await page.textContent(".card.wake"), /Needs an alias/);
});

await test("the details panel shows status, voice, and Activity and Library tabs", async (page) => {
  assert.deepEqual(await page.$$eval(".tabs [role=tab]", (nodes) => nodes.map((node) => node.textContent)), ["Profile", "Activity", "Library"]);
  assert.match(await page.textContent(".status-card"), /On Dot.*Not connected/);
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
  await page.click(".tabs >> text=Library");
  assert.match(await page.textContent(".tab-empty"), /Pages, files, and apps that Nova makes/);
  await page.reload();
  await page.waitForSelector(".tabs");
  assert.equal(await page.getAttribute(".tabs [aria-selected=true]", "aria-selected"), "true");
  assert.equal(await page.textContent(".tabs [aria-selected=true]"), "Library");
});

await test("Configure wake and Connect collapse and keep their state", async (page) => {
  assert.deepEqual(await page.$$eval(".group .group-title", (nodes) => nodes.map((node) => node.textContent)), ["Configure voice", "Configure wake", "Connect"]);
  assert.match(await page.textContent("[data-group=voice] summary"), /System voice, 1.0x/);
  assert.equal(await page.evaluate(() => document.querySelector("[data-group=voice]").open), false);
  assert.match(await page.textContent("[data-group=wake] summary"), /Not ready/);
  assert.equal(await page.evaluate(() => document.querySelector("[data-group=wake]").open), true);
  assert.match(await page.textContent(".card.wake"), /Wake name.*Wake route/);
  assert.match(await page.textContent(".card.connect"), /Plugin/);
  await page.click("[data-group=wake] summary");
  await page.waitForFunction(() => localStorage.getItem("group-wake") === "closed");
  assert.equal(await page.isVisible("text=Teach wake name…"), false);
  await page.reload();
  await page.waitForSelector(".group");
  assert.equal(await page.evaluate(() => document.querySelector("[data-group=wake]").open), false);
  assert.equal(await page.evaluate(() => document.querySelector("[data-group=connect]").open), true);
});

await test("a connected bot is asleep between prompts and working while a prompt waits", async (page) => {
  await page.evaluate(() => {
    const nova = window.mockState().setup.assistants[0];
    nova.signed_in = true;
    mockEmit("changed");
  });
  await page.waitForFunction(() => document.querySelector(".status-card")?.textContent.includes("Asleep"));
  assert.equal(await page.$$eval(".status-art .zz", (nodes) => nodes.length), 2);
  await page.evaluate(() => {
    window.mockState().history.NOVA.push({ time: 1762887600, prompt: "Book a table", answer: "" });
    mockEmit("changed");
  });
  await page.waitForFunction(() => document.querySelector(".status-card")?.textContent.includes("Working"));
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

await test("copy setup prompt shows the result", async (page) => {
  await page.click("text=Copy setup prompt");
  assert.equal(await page.textContent("#toast"), "Setup prompt copied");
  assert.equal(await page.isVisible("#toast"), true);
});

const inside = async (page, selector) => {
  const box = await page.locator(selector).boundingBox();
  assert.ok(box.y + box.height <= page.viewportSize().height, `${selector} ends at ${Math.round(box.y + box.height)} px`);
};
await test("keyboard shortcuts open bots, go back, and hide panels", async (page) => {
  const mod = "Meta";
  await page.keyboard.press(`${mod}+2`);
  assert.equal(await title(page), "Grok");
  await page.keyboard.press(`${mod}+BracketLeft`);
  assert.equal(await title(page), "Nova");
  await page.keyboard.press(`Control+${mod}+KeyS`);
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
  assert.equal(await page.getAttribute("#back", "title"), "Back (⌘[)");
  assert.equal(await page.getAttribute("#sidebar-toggle", "title"), "Collapse or expand the sidebar (⌃⌘S)");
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
  await page.click("text=Teach wake name…");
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

async function teachTo(page, name) {
  await page.click("#teach-start");
  await page.waitForFunction(() => document.getElementById("teach-start").textContent === "Done");
  await page.click("#teach-start");
  await page.waitForFunction((name) => document.querySelector(".who h1")?.textContent === name, name);
}

const originLinks = (page) => page.$$eval(".origin-links .link", (nodes) => nodes.map((node) => node.textContent));

await test("the details panel always shows the original name and icon as a sidebar-style row", async (page) => {
  assert.equal(await page.textContent(".origin-name"), "Nova");
  assert.equal(await page.textContent(".origin-card .muted"), "Dot, not connected");
  assert.equal(await page.textContent(".origin-card .avatar"), "N");
  assert.deepEqual(await originLinks(page), []);
  const [row, card] = await page.$$eval("nav button[aria-current] .avatar, .origin-card .avatar", (nodes) => nodes.map((node) => node.offsetWidth));
  assert.equal(card, row);
});

await test("an alias name saves only after the 5 takes and keeps the original below", async (page) => {
  await page.click(".name-line .icon");
  await page.fill(".rename", "Atlas");
  await page.press(".rename", "Enter");
  assert.equal(await page.textContent("#teach-title"), "Alias “Atlas”");
  assert.match(await page.textContent("#teach-text"), /name on Dot stays “Nova”/);
  assert.equal(await title(page), "Nova");
  await teachTo(page, "Atlas");
  assert.equal(await title(page), "Atlas");
  assert.deepEqual(await page.$$eval("nav .name", (nodes) => nodes.map((node) => node.textContent)), ["Atlas", "Grok"]);
  assert.equal(await page.textContent(".origin-name"), "Nova");
  assert.deepEqual(await originLinks(page), ["Use original name…"]);
  await page.click("text=Use original name…");
  assert.equal(await page.textContent("#teach-title"), "Use “Nova” again");
  await teachTo(page, "Nova");
  assert.deepEqual(await originLinks(page), []);
  assert.deepEqual(await page.$$eval("nav .name", (nodes) => nodes.map((node) => node.textContent)), ["Nova", "Grok"]);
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
  await page.click(".editor-tabs >> text=Upload");
  const [chooser] = await Promise.all([page.waitForEvent("filechooser"), page.click("text=Choose Image…")]);
  await chooser.setFiles({ name: "bot.png", mimeType: "image/png", buffer: Buffer.from(png, "base64") });
  await page.waitForSelector(".crop");
  assert.match(await page.textContent(".editor-body"), /bot\.png · 300×200/);
  await page.click(".editor-buttons >> text=Set Avatar");
  await page.waitForSelector(".who .avatar img");
}

await test("the avatar editor makes a Crewdy bot avatar and Reset goes back to the original", async (page) => {
  await page.click(".photo");
  assert.equal(await page.isVisible("#avatar-editor"), true);
  assert.equal(await page.isDisabled(".editor-tabs .reset"), true);
  assert.equal(await page.$$eval(".shape", (nodes) => nodes.length), 12);
  assert.equal(await page.$$eval(".swatch", (nodes) => nodes.length), 11);
  await page.click(".shape:nth-child(3)");
  await page.click(".swatch:nth-child(2)");
  assert.equal(await page.getAttribute(".shape:nth-child(3)", "aria-pressed"), "true");
  await page.click(".editor-buttons >> text=Set Avatar");
  await page.waitForSelector(".who .avatar img");
  assert.equal(await page.isVisible("#avatar-editor"), false);
  const size = await page.$eval(".who .avatar img", (img) => [img.naturalWidth, img.naturalHeight]);
  assert.deepEqual(size, [256, 256]);
  await page.click(".photo");
  await page.click(".editor-tabs >> text=Generate");
  assert.equal(await page.isDisabled(".editor-buttons >> text=Generate"), true);
  await page.click(".editor-tabs .reset");
  await page.waitForFunction(() => !document.querySelector(".who .avatar img"));
  await page.click(".photo");
  await page.keyboard.press("Escape");
  assert.equal(await page.isVisible("#avatar-editor"), false);
});

await test("an alias icon is cropped square, shows in the sidebar, and keeps the original below", async (page) => {
  await pickImage(page);
  const size = await page.$eval(".who .avatar img", (img) => [img.naturalWidth, img.naturalHeight]);
  assert.deepEqual(size, [256, 256]);
  assert.equal(await page.$$eval("nav button[aria-current] .avatar img", (nodes) => nodes.length), 1);
  assert.equal(await page.textContent(".origin-name"), "Nova");
  assert.deepEqual(await originLinks(page), ["Remove alias icon"]);
  await page.click("text=Remove alias icon");
  await page.waitForFunction(() => !document.querySelector(".who .avatar img"));
  assert.equal(await page.textContent(".who .avatar"), "N");
  assert.deepEqual(await originLinks(page), []);
});

await test("right-click on a bot opens the bot menu with pin, primary, unread, alias, hide, and delete", async (page) => {
  await page.click("nav button:has-text('Grok')", { button: "right" });
  await page.waitForSelector("#bot-menu:not([hidden])");
  assert.deepEqual(await page.$$eval("#bot-menu button", (n) => n.map((b) => b.textContent)),
    ["Pin", "Make Primary Bot", "Mark as Unread", "Copy conversation ID", "Set Alias Name…", "Set Alias Icon…", "Teach Wake Name…", "Hide from Sidebar", "Delete"]);
  assert.equal(await page.evaluate(() => document.activeElement.textContent), "Pin");
  await page.keyboard.press("Escape");
  assert.ok(await page.isHidden("#bot-menu"));
  await page.click("nav button:has-text('Grok')", { button: "right" });
  await page.click("#bot-menu >> text=Set Alias Name…");
  await page.waitForSelector(".rename");
  assert.equal(await title(page), "Grok");
  assert.equal(await page.inputValue(".rename"), "Grok");
});

await test("Make Primary Bot puts the bot first with a star, and Replace moves the star", async (page) => {
  await page.click("nav button:has-text('Grok')", { button: "right" });
  await page.click("#bot-menu >> text=Make Primary Bot");
  await page.waitForSelector(".pins .tile .badge.star");
  assert.deepEqual(await page.$$eval(".pins .tile .name", (n) => n.map((x) => x.textContent)), ["Grok"]);
  assert.deepEqual(await page.$$eval("nav .row .name", (n) => n.map((x) => x.textContent)), ["Nova"]);
  await page.click(".pins .tile", { button: "right" });
  assert.deepEqual(await page.$$eval("#bot-menu button", (n) => n.map((b) => b.textContent)).then((l) => l.filter((t) => /Pin|Primary|Replace|Delete/.test(t))), ["Replace with Different Bot"]);
  await page.click("#bot-menu >> text=Replace with Different Bot");
  await page.waitForSelector("#palette[open]");
  assert.equal(await page.getAttribute("#palette-input", "placeholder"), "Choose the new primary bot");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.querySelector(".pins .tile .badge.star")?.closest(".tile").textContent.includes("Nova"));
  assert.deepEqual(await page.$$eval(".pins .tile .name", (n) => n.map((x) => x.textContent)), ["Nova", "Grok"]);
});

await test("Pin, Hide, Mark as Unread, and Delete change the sidebar", async (page) => {
  const menu = async (bot, item) => { await page.click(`nav button[data-bot=${bot}]`, { button: "right" }); await page.click(`#bot-menu >> text=${item}`); };
  await menu("GROK", "Pin");
  await page.waitForSelector(".pins .tile[data-bot=GROK]");
  await menu("GROK", "Unpin");
  await page.waitForSelector("nav .row[data-bot=GROK]");
  await menu("GROK", "Mark as Unread");
  await page.waitForSelector("nav .row[data-bot=GROK].is-unread .badge.unread");
  await menu("GROK", "Hide from Sidebar");
  await page.waitForFunction(() => document.querySelector(".section-head")?.textContent === "Hidden Bots1");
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
  await page.evaluate(() => { mockState().setup.assistants[0].pinned = true; mockEmit("changed"); });
  await page.waitForSelector(".pins .tile");
  await page.hover(".pins .tile");
  await page.waitForSelector("#hover-card:not([hidden])");
  assert.match(await page.textContent("#hover-card"), /^NNovaYou have two meetings/);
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
  assert.deepEqual(await page.$$eval("#plus-menu button", (n) => n.map((b) => b.textContent.trim())), ["Attach files", "Teach a task"]);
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

const small = async (page) => {
  assert.ok(await width(page, ".chat") >= 360, `chat is ${await width(page, ".chat")} px`);
  await inside(page, ".composer");
  await inside(page, ".status");
  await inside(page, ".details");
  await shot(page, "small");
};
small.size = { width: 820, height: 520 };
await test("the smallest window keeps the chat, composer, and status inside", small);

const dark = async (page) => {
  const background = await page.$eval("body", (node) => getComputedStyle(node).backgroundColor);
  assert.equal(background, "rgb(20, 20, 20)");
  await shot(page, "dark");
};
dark.size = { width: 1180, height: 720 };
dark.scheme = "dark";
await test("dark mode uses the dark colours", dark);

await test("the sidebar corner shows the person and the crew size", async (page) => {
  assert.equal(await page.$$eval(".avatar.me svg", (nodes) => nodes.length), 2);
  assert.equal(await page.textContent("#crew-size"), "2 bots in your crew");
  await page.evaluate(() => mockSignIn({ email: "abc@example.com", display_name: "Sam Lee" }));
  await page.waitForFunction(() => document.querySelector("#account .avatar").textContent === "SL");
  await page.click("#account");
  assert.equal(await page.textContent("#menu-name"), "Sam Lee");
  assert.equal(await page.textContent("#menu-email"), "abc@example.com");
  await page.keyboard.press("Escape");
  const dot = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
  await page.evaluate((png) => mockSignIn({ picture: `data:image/png;base64,${png}` }), dot);
  await page.waitForSelector("#account .avatar img");
  assert.equal(await page.$eval("body", (node) => getComputedStyle(node).backgroundColor), "rgb(255, 255, 255)");
});

await test("the shortcut keys open bots, Add Bot, and the shortcuts sheet", async (page) => {
  const mod = process.platform === "darwin" ? "Meta" : "Control";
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

await test("the avatar shows a pencil and an Edit Avatar tip on hover", async (page) => {
  assert.equal(await page.$eval(".photo .tip", (node) => getComputedStyle(node).opacity), "0");
  await page.hover(".photo");
  await page.waitForFunction(() => getComputedStyle(document.querySelector(".photo .tip")).opacity === "1");
  assert.equal(await page.textContent(".photo .tip"), "Edit Avatar");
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

await test("an empty chat offers a hello, and Share, the mic, and the wave button work", async (page) => {
  await page.evaluate(() => { mockState().setup.assistants[0].signed_in = true; mockState().history = {}; mockEmit("changed"); });
  await page.click(".empty .starter:has-text('say hello')");
  assert.ok(await page.evaluate(() => calls.some(([cmd]) => cmd === "ask_intro")));
  assert.ok(await page.isDisabled("#share"));
  await page.evaluate(() => { mockReply("NOVA", "Hi"); });
  await page.waitForFunction(() => !document.getElementById("share").disabled);
  await page.click("#share");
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
  assert.match(await page.textContent("#assistants button .age"), /^(\d+[mhdw]|now)$/);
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
  await page.keyboard.press(process.platform === "darwin" ? "Meta+k" : "Control+k");
  await page.waitForSelector("#palette[open]");
  assert.equal(await page.evaluate(() => document.activeElement.id), "palette-input");
  await page.keyboard.type("grok");
  assert.equal(await page.textContent("#palette-list li[aria-selected=true] .label"), "Grok");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.getElementById("title").textContent.endsWith("Grok"));
  assert.ok(!(await page.isVisible("#palette")));
  await page.keyboard.press(process.platform === "darwin" ? "Meta+k" : "Control+k");
  await page.keyboard.type("sb");
  assert.equal(await page.textContent("#palette-list li[aria-selected=true] .label"), "Sync bots");
  await page.keyboard.press("Escape");
  await page.keyboard.press(process.platform === "darwin" ? "Meta+k" : "Control+k");
  await page.keyboard.type("zzzz");
  assert.equal(await page.textContent("#palette-list"), "No bot or command matches");
});

await test("Up recalls the last prompt and Shift+Cmd+C copies the last reply", async (page) => {
  await page.click("#prompt");
  await page.keyboard.press("ArrowUp");
  assert.equal(await page.inputValue("#prompt"), "What is on my calendar today");
  await page.locator(".messages").click({ position: { x: 5, y: 5 } });
  await page.keyboard.press(process.platform === "darwin" ? "Meta+Shift+c" : "Control+Shift+c");
  await page.waitForFunction(() => document.getElementById("toast").textContent === "Last reply copied");
  assert.ok(await page.evaluate(() => calls.some(([cmd, a]) => cmd === "copy_text" && a.text.startsWith("You have two meetings"))));
});

await test("Crewdy ships the Inter font for Linux", async (page) => {
  const faces = await page.evaluate(async () => (await document.fonts.load('16px "Inter"')).length);
  assert.ok(faces >= 1);
});

await test("Set Alias Name suggests easy wake names, and a click on one opens Teach", async (page) => {
  await page.click("nav button:has-text('Grok')", { button: "right" });
  await page.click("#bot-menu >> text=Set Alias Name…");
  await page.waitForSelector(".name-ideas .idea");
  const ideas = await page.$$eval(".name-ideas .idea:not(.more)", (n) => n.map((x) => x.textContent));
  assert.equal(ideas.length, 4);
  assert.ok(ideas.every((name) => /^[A-Za-z]{2,20}$/.test(name) && !name.startsWith("No")));
  await page.click(".name-ideas .more");
  assert.ok(await page.isVisible(".rename"));
  const pick = await page.textContent(".name-ideas .idea:not(.more)");
  await page.click(`.name-ideas .idea:has-text('${pick}')`);
  await page.waitForSelector("#teach[open]");
  assert.equal(await page.textContent("#teach-title"), `Alias “${pick}”`);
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
  assert.deepEqual(await page.$$eval(".tabs button", (n) => n.map((b) => b.tabIndex)), [0, -1, -1]);
  await page.keyboard.press("ArrowRight");
  assert.equal(await page.evaluate(() => document.activeElement.textContent), "Activity");
  assert.equal(await page.getAttribute(".tabs [aria-selected=true]", "data-key"), "tab-Activity");
  await page.keyboard.press("End");
  assert.equal(await page.evaluate(() => document.activeElement.textContent), "Library");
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

await test("Connect apps opens host settings and asks a bot which apps it has", async (page) => {
  await page.click("#connect-apps");
  await page.waitForSelector("#connect[open]");
  assert.deepEqual(await page.$$eval(".connect-host-head .name", (n) => n.map((x) => x.textContent)), ["ChatGPT", "Grok"]);
  await page.click("#connect >> text=Open ChatGPT Settings");
  assert.ok(await page.evaluate(() => calls.some(([cmd, a]) => cmd === "open_url" && a.url.startsWith("https://chatgpt.com/"))));
  await page.click(".connect-host:has-text('Grok') >> text=Ask Which Apps");
  await page.waitForFunction(() => calls.some(([cmd]) => cmd === "send_prompt"));
  assert.ok(!(await page.isVisible("#connect")));
  assert.deepEqual(await page.evaluate(() => calls.find(([cmd]) => cmd === "send_prompt")[1].bot), "GROK");
});

await test("on the icon rail Connect apps is one grid icon", async (page) => {
  await drag(page, "sidebar-resizer", 0);
  await page.waitForFunction(() => document.querySelector(".sidebar").getBoundingClientRect().width <= 64);
  assert.ok(await page.isVisible(".connect-apps .apps-grid"));
  assert.ok(!(await page.isVisible(".connect-apps .text")));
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
  assert.ok(await page.isVisible("text=Make Primary Bot"));
  assert.equal(await title(page), before, "the click does not open the bot");
});

await test("with no bots the app shows the welcome, an add row, and no details panel", async (page) => {
  await page.evaluate(() => { const v = mockState(); v.setup.assistants = []; v.page = ""; mockEmit("changed"); });
  await page.waitForSelector("text=Welcome to Crewdy");
  assert.equal(await page.$$eval("nav .row", (rows) => rows.map((r) => r.getAttribute("aria-label")).join()), "Add your first bot");
  assert.ok(await page.isVisible("nav .add-first .add-avatar svg"));
  assert.equal(await width(page, ".details"), 0);
  for (const id of ["composer", "details-toggle"]) assert.ok(!(await page.isVisible(`#${id}`)), id);
  await page.click("text=Add Your First Bot");
  assert.ok(await page.isVisible("#add-next"));
});

await test("an open bot brings back the chat and the details panel", async (page) => {
  await page.evaluate(() => { mockState().page = ""; mockEmit("changed"); });
  await page.waitForSelector("text=Choose a bot");
  assert.equal(await width(page, ".details"), 0);
  await page.click("nav .row >> nth=0");
  assert.ok(await page.isVisible("#composer"));
  assert.ok((await width(page, ".details")) > 0);
});

await browser.close();
for (const [status, name, why] of results) console.log(`${status}  ${name}${why ? `: ${why}` : ""}`);
const failed = results.filter(([status]) => status === "FAIL").length;
console.log(`${engine}: ${results.length - failed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);
