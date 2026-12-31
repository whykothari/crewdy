// The browser of a bot in the window: its picture, taking the control, and the box for a sign-in.
import assert from "node:assert/strict";
import { focused, inside, invoked, shot, test } from "./page-kit.mjs";

const at = (size, scheme, body) => Object.assign(body, { size, scheme });
const group = '#profile [data-group="computer"]';
const steps = async (page) => (await invoked(page, "steer_computer")).map(({ step }) => step);
const browse = async (page, change = {}) => {
  await page.evaluate((change) => mockBrowse("NOVA", change), change);
  await page.waitForSelector(`${group} .computer-picture:not([hidden])`);
};

await test("the details show the live page, and its address", async (page) => {
  assert.match(await page.textContent(`${group} summary`), /ComputerClosed/);
  await browse(page);
  assert.match(await page.textContent(`${group} summary`), /Open/);
  assert.match(await page.textContent(`${group} .computer`), /Flights to Oslohttps:\/\/travel\.example\/flights/);
  await page.locator(group).scrollIntoViewIfNeeded();
  await shot(page, "computer");
  // A closed group asks for no picture.
  await page.click(`${group} summary`);
  const count = (await invoked(page, "computer")).length;
  await page.waitForFunction((count) => calls.filter(([cmd]) => cmd === "computer").length > count, count);
  assert.equal((await invoked(page, "computer")).at(-1).picture, false);
});

await test("a computer with no browser says what to install", async (page) => {
  await page.evaluate(() => { window.mockNoBrowser = true; });
  await page.waitForSelector(`${group} >> text=No browser`);
  await page.click(`${group} summary`);
  await page.waitForSelector(`${group} >> text=Google Chrome, Chromium, Microsoft Edge, or Brave`);
});

await test("the person uses the page with the mouse and the keys, then gives it back", async (page) => {
  await browse(page);
  await page.click(`${group} >> text=Take control`);
  await page.waitForFunction(() => document.querySelector("#computer-page img")?.naturalWidth > 0);
  assert.equal(await focused(page), "computer-page");
  assert.equal(await page.inputValue("#computer-address"), "https://travel.example/flights");
  await inside(page, "#computer");
  await shot(page, "computer-sheet");
  const box = await page.locator("#computer-page img").boundingBox();
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 4);
  await page.keyboard.type("Os!");
  await page.keyboard.press("Backspace");
  await page.keyboard.press("Tab");
  await page.keyboard.press("Escape");
  await page.mouse.wheel(0, 120);
  await page.waitForFunction(() => calls.filter(([cmd]) => cmd === "steer_computer").length >= 8);
  const all = await steps(page);
  assert.ok(Math.abs(all[0].x - 640) < 3 && Math.abs(all[0].y - 200) < 3 && all[0].count === 1, JSON.stringify(all[0]));
  assert.deepEqual(all.slice(1, 7).map(({ key, text }) => [key, text]), [["O", "O"], ["s", "s"], ["!", "!"], ["Backspace", ""], ["Tab", ""], ["Escape", ""]]);
  assert.equal(all[7].kind, "scroll");
  assert.ok(await page.isVisible("#computer"), "Escape goes to the page");
  await page.fill("#computer-address", "docs.example/start");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.getElementById("computer-address").value === "https://docs.example/start");
  await page.click("#computer-back");
  await page.focus("#computer-page");
  await page.keyboard.press("Shift+Escape");
  assert.equal(await focused(page), "computer-done");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => calls.filter(([cmd]) => cmd === "control_computer").length === 2);
  assert.deepEqual((await invoked(page, "control_computer")).map(({ on }) => on), [true, false]);
  await page.waitForSelector(`${group} >> text=Take control`);
});

await test("a control that ends keeps its sheet, and sends no more keys", async (page) => {
  await browse(page);
  await page.click(`${group} >> text=Take control`);
  await page.waitForFunction(() => document.querySelector("#computer-page img")?.naturalWidth > 0);
  await page.evaluate(() => mockBrowse("NOVA", {}));
  await page.waitForSelector("#computer-note >> text=Your control ended");
  await page.keyboard.type("secret");
  assert.deepEqual([await steps(page), await page.inputValue("#prompt")], [[], ""]);
  await page.click("#computer-done");
  await page.waitForSelector("#computer", { state: "hidden" });
});

await test("a reset asks first", async (page) => {
  await browse(page);
  await page.click(`${group} >> text=Reset…`);
  await page.waitForSelector("#confirm[open] >> text=deletes its cookies");
  await page.keyboard.press("Escape");
  assert.equal((await invoked(page, "reset_browser")).length, 0);
  await page.click(`${group} >> text=Reset…`);
  await page.click("#confirm-ok");
  await page.waitForSelector(`${group} >> text=No page is open`);
  assert.deepEqual(await invoked(page, "reset_browser"), [{ bot: "NOVA" }]);
});

await test("a sign-in shows its exact site, and the typed text leaves the window", async (page) => {
  await page.focus("#prompt");
  await page.keyboard.type("my message");
  await page.evaluate(() => mockLogin());
  await page.waitForSelector("#logins >> text=Nova asks you to sign in to travel.example");
  // The box waits for a click, so it takes nothing that the person types now.
  assert.equal(await focused(page), "prompt");
  await shot(page, "login-bar");
  await page.click("#logins >> text=Sign in…");
  assert.equal(await page.textContent(".login-site"), "https://travel.example");
  assert.equal(await page.innerText(".login-page"), "Page\nSign in to Example Travel, /account/sign-in\nButton\nSign in");
  await page.waitForSelector("#login >> text=Nova says: “I need your trips to find the booking number.”");
  assert.equal(await page.getAttribute("#login input[type=password]", "type"), "password");
  await page.keyboard.type("nova@example.com");
  await page.keyboard.press("Enter");
  await page.waitForSelector("#login [role=alert] >> text=Fill in the boxes first");
  assert.equal(await page.evaluate(() => document.activeElement.type), "password");
  await page.keyboard.type("Winter-boat-77!");
  await page.check("#login input[type=checkbox]");
  await inside(page, "#login");
  await shot(page, "login-sheet");
  // A click on a checkbox does not move the focus in WebKit.
  await page.focus("#login input[type=password]");
  await page.keyboard.press("Enter");
  await page.waitForSelector("#login", { state: "hidden" });
  assert.deepEqual((await invoked(page, "answer_login")).at(-1), { id: "login-1", user: "nova@example.com", password: "Winter-boat-77!", code: "", save: true });
  await page.waitForSelector("#login input", { state: "detached" });
  assert.equal(await page.isVisible("#logins"), false);
  assert.equal(await page.inputValue("#prompt"), "my message");
  await browse(page);
  await page.waitForSelector(`${group} >> text=Saved sign-ins of all bots`);
  await page.click(`${group} .saved-logins >> text=Remove`);
  await page.click("#confirm-ok");
  await page.waitForSelector(`${group} .saved-logins`, { state: "detached" });
});

await test("a saved sign-in, a code, a refusal, and a sign-in by hand", async (page) => {
  await page.evaluate(() => mockLogin({ saved: true }));
  await page.click("#logins >> text=Sign in…");
  await shot(page, "login-saved");
  await page.click("#login >> text=Use the saved sign-in");
  await page.waitForSelector("#login", { state: "hidden" });
  await page.evaluate(() => mockLogin({ id: "login-2", user: false, password: false, code: true }));
  await page.click("#logins >> text=Sign in…");
  assert.equal(await page.locator("#login input[type=checkbox]").count(), 0);
  await page.keyboard.type("123456");
  await page.keyboard.press("Enter");
  await page.waitForSelector("#login", { state: "hidden" });
  await page.evaluate(() => mockLogin({ id: "login-3" }));
  await page.click("#logins >> text=Refuse");
  await page.evaluate(() => mockLogin({ id: "login-4" }));
  await page.click("#logins >> text=Sign in…");
  await page.click("#login >> text=Do it in the browser");
  await page.click("#computer-done");
  await page.waitForSelector("#confirm[open] >> text=Did you sign in?");
  await page.click("#confirm-ok");
  await page.waitForSelector("#logins", { state: "hidden" });
  const sent = (await invoked(page, "answer_login")).map(({ id, ...answer }) => answer);
  assert.deepEqual(sent, [{ use_saved: true }, { user: "", password: "", code: "123456", save: false }, { refuse: true }, { by_hand: true }]);
  // A sign-in that ends keeps its box, so the next keys do not go to the chat.
  await page.evaluate(() => mockLogin({ id: "login-5" }));
  await page.click("#logins >> text=Sign in…");
  await page.keyboard.type("nova");
  await page.evaluate(() => mockLoginGone());
  await page.waitForSelector("#login >> text=This sign-in ended");
  await shot(page, "login-ended");
  await page.keyboard.type("Winter-boat-77!");
  await page.keyboard.press("Enter");
  assert.deepEqual(await page.$$eval("#login input", (nodes) => nodes.map(({ value, disabled }) => [value, disabled])), [["", true], ["", true], ["", true]]);
  assert.equal(await page.inputValue("#prompt"), "");
  assert.equal((await invoked(page, "answer_login")).length, 4);
  await page.click("#login >> text=Close");
  await page.waitForSelector("#login", { state: "hidden" });
});

await test("a sign-in in another chat shows in the bar on top", async (page) => {
  await page.evaluate(() => mockLogin({ chat: "GROK", bot: "GROK" }));
  await page.waitForSelector("#needs-bar >> text=Grok waits for your approval: Sign in to travel.example");
  await page.click("#needs-bar");
  await page.waitForSelector("#logins >> text=Grok asks you to sign in");
});

await test("an approval for a site or a button has its own words", async (page) => {
  await page.evaluate(() => { mockState().history.NOVA.push({ time: 1762885000, prompt: "Book it", status: "working" }); mockEmit("changed"); });
  await page.evaluate(() => mockAsk("NOVA", "https://travel.example/flights", { tool: "browser_open", title: "Open travel.example in its browser", rule: "browser_open: travel.example", input: '{"url":"https://travel.example/flights"}' }));
  await page.click("text=Always allow travel.example");
  await page.waitForSelector("#profile [data-group=rules] summary >> text=1");
  await page.evaluate(() => { mockState().approvals = []; mockTool("NOVA", { id: "call-1", status: "done" }); mockAsk("NOVA", 'Page: https://travel.example/flights\nButton: "Place order"', { tool: "browser_act", title: "Click a button on travel.example", sensitive: "form", input: '{"action":"click"}' }); });
  await page.waitForSelector("text=This sends a form to the site, so Crewdy asks you each time.");
  await shot(page, "browser-approval");
});

await test("the sheets fit a dark window", at({ width: 1180, height: 720 }, "dark", async (page) => {
  await browse(page);
  await page.locator(group).scrollIntoViewIfNeeded();
  await page.click(`${group} >> text=Take control`);
  await page.waitForFunction(() => document.querySelector("#computer-page img")?.naturalWidth > 0);
  await shot(page, "computer-sheet-dark");
  await page.click("#computer-done");
  await page.evaluate(() => mockLogin({ saved: true }));
  await page.click("#logins >> text=Sign in…");
  await shot(page, "login-dark");
}));

// A narrow window has no details, so the person gets to the page from the sign-in.
await test("the sheets fit a window of 760 px", at({ width: 760, height: 560 }, "light", async (page) => {
  await page.evaluate(() => { mockBrowse("NOVA"); mockLogin({ saved: true, site: "https://a-very-long-name-for-a-sign-in-page.travel.example" }); });
  await shot(page, "login-bar-narrow");
  await page.click("#logins >> text=Sign in…");
  await inside(page, "#login");
  await shot(page, "login-narrow");
  await page.click("#login >> text=Do it in the browser");
  await page.waitForFunction(() => document.querySelector("#computer-page img")?.naturalWidth > 0);
  await inside(page, "#computer-done");
  await shot(page, "computer-sheet-narrow");
}));

const teach = async (page) => {
  await page.click("#profile >> text=Routines");
  await page.click("text=Teach by doing…");
  await page.waitForSelector("#computer[open] >> text=Teach Nova a task");
  await page.fill("#computer-address", "shop.example/orders");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.querySelector("#computer-page img")?.naturalWidth > 0);
};

await test("Cancel ends the lesson and keeps no step", async (page) => {
  await teach(page);
  await page.waitForSelector("#computer-steps >> text=Step 1");
  await page.click("#computer-cancel");
  await page.click("dialog[open] >> text=Throw away >> nth=-1");
  await page.waitForFunction(() => !document.getElementById("computer").open);
  assert.equal((await invoked(page, "end_lesson")).length, 1);
  assert.equal(await page.isVisible("#routine"), false);
});

await test("a task that the person does once becomes a routine", async (page) => {
  await page.evaluate(() => { window.mockWriter = new Promise((resolve) => { window.mockWrite = resolve; }); });
  await teach(page);
  await page.waitForSelector("#computer-steps >> text=Step 1: Open https://shop.example/orders");
  await page.click("#computer-page img");
  await page.waitForSelector('#computer-steps >> text=Step 2: Click the button "Open orders"');
  await inside(page, "#computer");
  await shot(page, "teach-sheet");
  await page.click("#computer-done");
  await page.waitForSelector("#routine[open]");
  assert.equal(await page.isVisible("#computer"), false);
  assert.deepEqual([(await invoked(page, "end_lesson")).length, (await invoked(page, "control_computer")).length], [1, 0]);
  assert.equal(await page.inputValue("#routine-name"), "Task on shop.example");
  assert.equal(await page.inputValue("#routine-steps"), 'Open https://shop.example/orders\nClick the button "Open orders"');
  assert.match(await page.getAttribute("#routine-instruction", "placeholder"), /Nova writes this/);
  assert.equal(await page.isVisible("#routine-kind"), false);
  await page.evaluate(() => mockWrite());
  await page.waitForFunction(() => document.getElementById("routine-instruction").value.startsWith("Look at the open orders"));
  await inside(page, "#routine");
  await shot(page, "teach-routine");
  await page.fill("#routine-steps", "Open https://shop.example/orders");
  await page.click("#routine >> text=Save");
  await page.waitForSelector("#routine", { state: "hidden" });
  const { routine } = (await invoked(page, "save_routine")).at(-1);
  assert.deepEqual([routine.name, routine.steps, routine.kind, routine.schedule], ["Task on shop.example", "Open https://shop.example/orders", "routine", "0 8 * * mon-fri"]);
  await page.waitForSelector("#profile .item >> text=You taught this");
  await shot(page, "teach-card");
  await page.click('[aria-label="Edit Task on shop.example"]');
  assert.equal(await page.inputValue("#routine-steps"), "Open https://shop.example/orders");
  await page.click("#routine-cancel");
  await page.click("text=New routine…");
  assert.equal(await page.isVisible("#routine-steps"), false);
});

await test("the words of the person stay, and a lesson with no step saves nothing", async (page) => {
  await page.evaluate(() => { window.mockWriter = new Promise((resolve) => { window.mockWrite = resolve; }); });
  await browse(page);
  await page.click(`${group} >> text=Teach…`);
  await page.waitForSelector("#computer[open]");
  await page.click("#computer-done");
  await page.waitForSelector("text=Crewdy saw no step");
  assert.equal(await page.isVisible("#routine"), false);
  await teach(page);
  await page.click("#computer-done");
  await page.fill("#routine-instruction", "My own words");
  await page.evaluate(() => mockWrite());
  await page.waitForTimeout(100);
  assert.equal(await page.inputValue("#routine-instruction"), "My own words");
  await page.keyboard.press("Escape");
  await page.waitForSelector("#confirm[open] >> text=Throw away this task?");
  await shot(page, "teach-throw-away");
  await page.keyboard.press("Escape");
  await page.waitForSelector("#confirm", { state: "hidden" });
  assert.equal(await page.inputValue("#routine-instruction"), "My own words");
  await page.click("#routine-cancel");
  await page.click("#confirm-ok");
  await page.waitForSelector("#routine", { state: "hidden" });
  await page.evaluate(() => { window.mockNoWriter = true; });
  await page.click("text=Teach by doing…");
  await page.fill("#computer-address", "shop.example");
  await page.keyboard.press("Enter");
  await page.waitForSelector("#computer-steps >> text=Step 1");
  await page.click("#computer-done");
  await page.waitForSelector('#routine-instruction[placeholder^="Nova could not write this"]');
});

await test("the steps stay when the control ends by itself, and a full lesson says so", async (page) => {
  await teach(page);
  await page.evaluate(() => { mockLesson({ full: true }); });
  await page.waitForSelector("#computer-steps >> text=no room for more steps");
  await page.evaluate(() => { mockLesson({ control: false }); });
  await page.waitForSelector("#routine[open]");
  assert.equal(await page.inputValue("#routine-steps"), "Open https://shop.example/orders");
});

await test("the Teach sheets fit a small dark window", at({ width: 1180, height: 600 }, "dark", async (page) => {
  await teach(page);
  await inside(page, "#computer-done");
  await shot(page, "teach-sheet-dark");
  await page.click("#computer-done");
  await page.waitForFunction(() => document.getElementById("routine-instruction").value);
  await shot(page, "teach-routine-dark");
  await page.locator("#routine >> text=Save").scrollIntoViewIfNeeded();
  await inside(page, "#routine");
}));
