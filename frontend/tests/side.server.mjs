// Reminders, quiet runs, a message that the person changes before it goes out, and side chats, against the real core.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { SEND, serveNotes } from "./notes-app.mjs";
import { act, allow, call, crew, ended, openCrew, say, shot, test, tool, turns, typed, until } from "./server-kit.mjs";

const AT = "2031-01-02 09:30";
const routine = (bot, change = {}) => ({ id: 0, bot, name: "Look", instruction: "Look at my mail", schedule: "0 8 * * *", on: true, ...change });
const send = (card) => card.getByRole("button", { name: "Send", exact: true }).click();
const runNow = async (server, id) => {
  const before = (await call(server, "routine_runs", { id })).length;
  await call(server, "run_routine", { id });
  const [run] = await until(() => call(server, "routine_runs", { id }), ([run, ...more]) => more.length === before && ["done", "quiet", "failed"].includes(run.status));
  return run;
};
// Asks in a side chat, and waits for the answer. The person decides an approval in between.
const askSide = async (server, chat, text, side = null, decision) => {
  const count = side ? (await turns(server, side)).length : 0;
  const id = await call(server, "ask_side", { chat, side, text });
  if (decision) await allow(server, decision);
  return { id, turn: (await until(() => turns(server, id), (list) => list.length > count && ended(list))).at(-1) };
};

await test("a bot sets a reminder with no question, the chat has Undo, and the reminder comes as its message", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  await typed(page, tool("create_reminder", { text: "Call Sam", at: AT }));
  await page.waitForSelector(".call-name >> text=Set a reminder");
  await page.waitForSelector(".reply >> text=Made reminder 1 for 2031-01-02 09:30");
  const [saved] = await call(server, "list_routines", { bot: nova });
  assert.deepEqual([saved.kind, saved.name, saved.at, saved.level, saved.on], ["reminder", "Call Sam", AT, "notice", true]);
  await page.click(".call-line >> text=Undo");
  await until(() => call(server, "list_routines"), (list) => !list.length);
  await page.waitForFunction(() => !document.querySelector(".call-line"));

  // Nobody says yes to it, so the bot cannot choose that Crewdy says it aloud.
  await typed(page, tool("create_reminder", { text: "Buy milk", at: AT, level: "urgent" }));
  const [milk] = await until(() => call(server, "list_routines"), (list) => list.length === 1);
  await until(() => turns(server, nova), ended);
  assert.equal(milk.level, "notice");
  const again = await say(server, nova, tool("create_reminder", { text: "Buy milk", at: AT }));
  assert.match(again.answer, /there is no second one/);
  assert.equal((await call(server, "list_routines")).length, 1);
  await call(server, "run_routine", { id: milk.id });
  await page.waitForSelector(".routine-line >> text=Reminder");
  await shot(page, "reminder");
  const last = (await turns(server, nova)).at(-1);
  assert.deepEqual([last.prompt, last.answer, last.status, last.harness], ["", "Buy milk", "done", ""], "no agent ran");
  for (const [input, why] of [[{ text: "x", at: "2020-01-02 09:30" }, /over already/], [{ text: "x", at: "at 5" }, /not a date/]]) {
    const turn = await say(server, nova, tool("create_reminder", input));
    assert.match(turn.answer + turn.calls[0].output, why);
  }
});

await test("a reminder comes late and once after a sleep, and a run that did not finish says so", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  await call(server, "save_routine", { routine: routine(nova, { kind: "reminder", instruction: "Call Sam", schedule: "", at: AT, level: "notice" }) });
  await call(server, "save_routine", { routine: routine(nova, { name: "Trip list", instruction: "fail", schedule: "", at: AT }) });
  const { DatabaseSync } = await import("node:sqlite");
  const db = new DatabaseSync(path.join(server.data, "crewdy.db"), { timeout: 5000 });
  db.exec("UPDATE routines SET next = unixepoch() - 3600");
  db.close();
  const list = await until(() => turns(server, nova), (all) => all.length === 2 && ended(all));
  const reminder = list.find((turn) => turn.prompt === "");
  assert.match(reminder.answer, /^Call Sam\n\nThis reminder was for 2031-01-02 at 09:30\.$/);
  const [first, second] = await call(server, "list_routines", { bot: nova });
  assert.deepEqual([first.on, first.status, second.on, second.status], [false, "done", false, "failed"]);
  const [run] = await call(server, "routine_runs", { id: first.id });
  assert.match(run.note, /^Late/);
  await page.click('#profile [data-key="tab-Routines"]');
  await page.locator(".item", { hasText: "Trip list" }).locator("text=Did not finish").waitFor();
  assert.match((await say(server, nova, tool("list_routines", {}))).answer, /Trip list .*did not finish/);
});

await test("a time that the summer time skips gets a clear error", async ({ server }) => {
  const [nova] = await crew(server, "Nova");
  const save = (at) => call(server, "save_routine", { routine: routine(nova, { kind: "reminder", schedule: "", at }) });
  await assert.rejects(save("2027-03-28 02:30"), /does not come, because the clocks go forward/);
  await assert.rejects(save("2027-02-30 02:30"), /is not a date and a time/);
  await save("2027-03-28 03:30");
}, { TZ: "Europe/Berlin" });

await test("a reminder shows its notice in the quiet hours too", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova", "Rex");
  await page.waitForSelector("#title >> text=Rex");
  await call(server, "set_settings", { settings: { ...await call(server, "settings"), quiet_from: "00:00", quiet_to: "23:59" } });
  const id = await call(server, "save_routine", { routine: routine(nova, { kind: "reminder", instruction: "Call Sam", schedule: "", at: AT, level: "notice" }) });
  await call(server, "run_routine", { id });
  await page.click(".notice-text >> text=Call Sam");
  await page.waitForSelector("#title >> text=Nova");
  await page.waitForSelector(".reply >> text=Call Sam");
});

await test("the person makes a reminder in the window, and a bot asks before it makes work for one date", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  await page.click('#profile [data-key="tab-Routines"]');
  await page.click("text=New routine…");
  await page.selectOption("#routine-kind select", { label: "Reminder" });
  await page.fill("#routine-instruction", "Call Sam about Friday");
  await page.fill("#routine-when [type=date]", "2031-01-02");
  await page.fill("#routine-when [type=time]", "09:30");
  await page.click("#routine >> text=Save");
  await page.waitForSelector(".item-name >> text=Call Sam about Friday");
  const [saved] = await call(server, "list_routines", { bot: nova });
  assert.deepEqual([saved.kind, saved.at, saved.schedule], ["reminder", AT, ""]);
  const once = { name: "Trip list", instruction: "Make my packing list", at: AT };
  const refused = await act(server, nova, "create_routine", once, "refuse");
  assert.match(refused.approval.detail, /When: Once, 2031-01-02 09:30/);
  assert.equal((await call(server, "list_routines")).length, 1);
  await act(server, nova, "create_routine", once, "once");
  const made = (await call(server, "list_routines")).find((item) => item.kind === "routine");
  assert.deepEqual([made.at, made.schedule, made.quiet, made.on], [AT, "", false, true], "the person waits for the result");
  await assert.rejects(call(server, "save_routine", { routine: routine(nova, { at: AT }) }), /not both/);
});

await test("a quiet run leaves no message, a routine that always reports does, and so does the first taught run", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  const nothing = { instruction: "[[nothing to report]]" };
  const quiet = await call(server, "save_routine", { routine: routine(nova, { ...nothing, quiet: true }) });
  assert.equal((await runNow(server, quiet)).status, "quiet");
  assert.deepEqual(await turns(server, nova), []);
  const loud = await call(server, "save_routine", { routine: routine(nova, nothing) });
  assert.equal((await runNow(server, loud)).status, "done");
  const taught = await call(server, "save_routine", { routine: routine(nova, { ...nothing, steps: "Open https://a.example", quiet: true }) });
  assert.equal((await runNow(server, taught)).status, "done");
  assert.equal((await runNow(server, taught)).status, "quiet");
  await page.click('#profile [data-key="tab-Routines"]');
  await page.click(".item >> text=Runs");
  await page.waitForSelector(".run-status >> text=Nothing to report");
  await shot(page, "quiet-run");
});

await test("a message goes out with the text of the person, and the bot hears what changed", async ({ page, server }) => {
  const notes = await serveNotes();
  notes.app.tools.push(SEND);
  try {
    const [nova] = await openCrew(page, server, "Nova");
    await call(server, "add_connection", { name: "Mail", place: notes.url });
    await call(server, "set_app_bot", { app: "mail", bot: nova, on: true });
    const draft = { to: "sam@example.com", subject: "Friday", body: "Can we meet on Friday?" };
    await typed(page, tool("mail__send_message", draft));
    const card = page.locator(".approval");
    await card.getByLabel("Subject").waitFor();
    const { approvals: [{ id: open }] } = await call(server, "view");
    const fields = await call(server, "approval_fields", { id: open });
    assert.deepEqual(fields.map((field) => [field.name, field.value]).sort(), Object.entries(draft).sort());
    assert.ok((await call(server, "audit_page", {})).some((line) => line.who === "you" && line.result === "showed the whole text of the message"));
    await card.getByLabel("Body").fill("x".repeat(201));
    await send(card);
    await card.locator(".field-error >> text=Use 200 characters or fewer").waitFor();
    // A private detail that the person typed gets the same warning as one of the bot.
    await card.getByLabel("Body").fill("My card is 4111 1111 1111 1111");
    await send(card);
    await card.locator(".approval-warnings >> text=1111").waitFor();
    assert.deepEqual(notes.app.sent, []);
    await card.getByLabel("Subject").fill("");
    await card.getByLabel("Body").fill("Can we meet on Monday?");
    await shot(page, "message-card");
    await send(card);
    await page.waitForSelector(".reply >> text=Sent to sam@example.com");
    await assert.rejects(call(server, "approval_fields", { id: open }), /does not wait any more/);
    assert.deepEqual(notes.app.sent, [{ to: "sam@example.com", body: "Can we meet on Monday?" }]);
    const [turn] = (await turns(server, nova)).slice(-1);
    assert.match(turn.answer, /The person changed your message on the card/);
    assert.deepEqual(JSON.parse(turn.calls[0].input), notes.app.sent[0]);
    await page.click(".call summary");
    await page.waitForSelector(".call-who >> text=You changed this message, then sent it");
    assert.equal((await page.locator(".call-body pre").allTextContents()).at(-1), "Sent to sam@example.com");
    const log = await call(server, "audit_page", {});
    assert.ok(log.some((line) => line.kind === "decision" && /Monday/.test(line.input) && line.who === "you"));

    // Send with no change sends the words of the bot, and a tool that sends nothing has the old card.
    const same = await act(server, nova, "mail__send_message", draft, "once");
    assert.deepEqual([notes.app.sent[1], /changed your message/.test(same.turn.answer)], [draft, false]);
    const { approval } = await act(server, nova, "mail__add_note", { text: "Tea" }, "refuse");
    assert.deepEqual(approval.fields, []);
  } finally { notes.close(); }
});

await test("a side chat answers while the bot works, and nothing of it goes in the main chat", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  await say(server, nova, "My trip is to Japan");
  await typed(page, "slow");
  await page.waitForSelector("#stop:not([hidden])");
  await typed(page, "/btw What is a visa?");
  await page.waitForSelector("#aside-messages .reply >> text=You said: What is a visa?");
  await shot(page, "side-chat");
  const main = await turns(server, nova);
  assert.deepEqual(main.map((turn) => turn.prompt), ["My trip is to Japan", "slow"]);
  assert.equal(main[1].status, "working", "the bot still works");
  const [side] = await call(server, "list_side_chats", { chat: nova });
  assert.deepEqual([side.title, side.turns], ["What is a visa?", 1]);

  // It has tools that read, and none that starts work or changes something.
  const ask = async (text) => (await askSide(server, nova, text, side.id)).turn;
  assert.equal((await ask(tool("list_pages", {}))).calls[0].status, "done");
  for (const name of ["create_reminder", "create_routine", "create_task", "notify_user", "browser_open", "remember"]) {
    assert.notEqual((await ask(tool(name, { text: "x", at: AT }))).calls[0].status, "done", name);
  }
  assert.deepEqual(await call(server, "list_routines"), []);

  // An approval works in the panel.
  await page.fill("#aside-prompt", "run ls");
  await page.press("#aside-prompt", "Enter");
  await page.click("#aside-messages .approval >> text=Allow once");
  await page.waitForFunction(() => !document.querySelector("#aside-messages .approval"));
  await page.click("#stop");
  await until(() => turns(server, nova), ended);

  await page.click("#aside-list");
  await page.locator("#aside-messages .item >> text=Delete").click();
  await page.click("#confirm-ok");
  await page.waitForSelector("text=No side chats yet");
  assert.deepEqual(await turns(server, side.id), []);
  await call(server, "ask_side", { chat: nova, text: "One more" });
  await call(server, "delete_chat", { bot: nova });
  assert.deepEqual(await call(server, "list_side_chats", { chat: nova }), [], "it goes with its main chat");
});

await test("the lead bot of a group answers on the side, and a wrong side chat does nothing", async ({ server }) => {
  const [nova, rex] = await crew(server, "Nova", "Rex");
  const group = await call(server, "save_chat", { chat: { id: "", kind: "group", name: "Trip", bots: [rex, nova] } });
  const id = await call(server, "ask_side", { chat: group, text: "Who leads?" });
  const [turn] = await until(() => turns(server, id), ended);
  assert.deepEqual([turn.bot, turn.origin], [rex, "side"]);
  await call(server, "show_app", { page: id });
  assert.equal(JSON.parse(readFileSync(path.join(server.data, "state.json"))).page, group, "the island opens the main chat");
  await assert.rejects(call(server, "ask_side", { chat: nova, side: id, text: "x" }), /another chat/);
  await assert.rejects(call(server, "delete_side_chat", { id: nova }), /no side chat/);
  await assert.rejects(call(server, "ask_side", { chat: nova, text: " " }), /Type a prompt first/);
});

await test("a side chat changes no file, and a tool of an app asks there as in the main chat", async ({ page, server }) => {
  const notes = await serveNotes();
  try {
    const [nova] = await openCrew(page, server, "Nova");
    const { id, turn: touch } = await askSide(server, nova, "run touch x");
    assert.deepEqual([touch.calls[0].status, touch.calls[0].who], ["refused", "Crewdy"]);
    assert.equal(existsSync(path.join(server.data, "bots", nova, "files", "x")), false);
    for (const line of ["run cat a > b", "run ls && rm a", "run python3 a.py", "run ls /etc"]) {
      assert.equal((await askSide(server, nova, line, id)).turn.calls[0].status, "refused", line);
    }
    assert.equal((await call(server, "view")).approvals.length, 0, "no yes changes that");
    assert.equal((await askSide(server, nova, "run ls", id, "once")).turn.calls[0].status, "done");
    // The same line asks in the main chat.
    await call(server, "send_prompt", { bot: nova, text: "run touch x" });
    await allow(server, "refuse");

    await call(server, "add_connection", { name: "Notes", place: notes.url });
    await call(server, "set_app_bot", { app: "notes", bot: nova, on: true });
    const add = tool("notes__add_note", { text: "Tea" });
    await askSide(server, nova, add, id, "refuse");
    assert.deepEqual(notes.app.notes, ["Buy milk"]);
    assert.equal((await askSide(server, nova, add, id, "once")).turn.calls[0].status, "done");
    assert.deepEqual(notes.app.notes, ["Buy milk", "Tea"]);
    await page.click("#chat-menu");
    await page.click("#bot-menu >> text=Old Side Chats");
    await page.click(".aside-title");
    await page.locator("#aside-messages .call summary").first().click();
    await page.waitForSelector("#aside-messages .call-who >> text=Refused, because a side chat only reads");
    await shot(page, "side-refused");
  } finally { notes.close(); }
});

await test("Stop and Try again work in a side chat, and stay in it", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  await typed(page, "/btw slow");
  await page.click("#aside-stop");
  await page.waitForSelector("#aside-retry >> text=Nova did not finish this answer.");
  const [side] = await call(server, "list_side_chats", { chat: nova });
  assert.deepEqual((await turns(server, side.id)).map((turn) => turn.status), ["interrupted"]);
  await page.click("#aside-retry >> text=Try again");
  await until(() => turns(server, side.id), (list) => list.length === 2 && list[1].status === "working");
  // The bot has its own place for the main chat, so it answers there at the same time.
  await say(server, nova, "Hello");
  await page.click("#aside-stop");
  const list = await until(() => turns(server, side.id), ended);
  assert.deepEqual(list.map(({ prompt, origin, status }) => [prompt, origin, status]), Array(2).fill(["slow", "side", "interrupted"]));
  assert.deepEqual((await turns(server, nova)).map((turn) => turn.prompt), ["Hello"]);
});

await test("a deleted bot or group takes its side chats with it, also one that works", async ({ server }) => {
  const [, nova, rex, kim] = await crew(server, "Max", "Nova", "Rex", "Kim");
  const group = await call(server, "save_chat", { chat: { id: "", kind: "group", name: "Trip", bots: [kim, rex] } });
  const ids = [];
  for (const chat of [nova, group, rex]) {
    ids.push((await askSide(server, chat, "What is a visa?")).id);
    ids.push(await call(server, "ask_side", { chat, text: "slow" }));
  }
  const left = async () => { const all = []; for (const id of ids) all.push((await turns(server, id)).length); return all; };
  assert.deepEqual(await left(), Array(6).fill(1));
  await call(server, "remove_chat", { chat: group });
  assert.deepEqual(await left(), [1, 1, 0, 0, 1, 1]);
  await call(server, "delete_bot", { bot: nova });
  assert.deepEqual(await left(), [0, 0, 0, 0, 1, 1]);
  assert.deepEqual(await call(server, "list_side_chats", { chat: nova }), []);
  assert.equal((await call(server, "list_side_chats", { chat: rex })).length, 2);
});
