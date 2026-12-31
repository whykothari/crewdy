// Messages from the phone against the real core, with a small Telegram on this computer.
import { createServer } from "node:http";
import assert from "node:assert/strict";

const KEY = `123456:${"Ab-_9".repeat(7)}`;
const telegram = { updates: [], sent: [], seen: [], wait: [], next: 1, broken: 0 };
const OWNER = { id: 5, is_bot: false, first_name: "Sam" };

const server = createServer((request, response) => {
  let body = "";
  request.on("data", (chunk) => { body += chunk; });
  request.on("end", () => {
    const [, key, method] = request.url.match(/^\/bot([^/]+)\/(\w+)$/) ?? [];
    const input = JSON.parse(body || "{}");
    const answer = (status, value) => response.writeHead(status, { "Content-Type": "application/json" }).end(JSON.stringify(value));
    if (key !== KEY) return answer(401, { ok: false, error_code: 401, description: "Unauthorized" });
    if (method === "getMe") return answer(200, { ok: true, result: { id: 1, is_bot: true, username: "nova_home_bot" } });
    if (method !== "getUpdates") {
      telegram.sent.push({ method, ...input });
      return answer(200, { ok: true, result: true });
    }
    telegram.seen.push(input);
    const give = () => answer(200, { ok: true, result: telegram.updates.filter((update) => update.update_id >= input.offset) });
    if (telegram.updates.some((update) => update.update_id >= input.offset)) return give();
    telegram.wait.push(give);
    response.on("close", () => { telegram.wait = telegram.wait.filter((item) => item !== give); });
  });
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
server.unref();
process.env.CREWDY_TEST_TELEGRAM = `http://127.0.0.1:${server.address().port}`;

const { test, call, crew, until, turns, ended, openCrew, shot, tool } = await import("./server-kit.mjs");

function write(text, change = {}) {
  const id = telegram.next++;
  telegram.updates.push({ update_id: id, message: { message_id: id, date: Math.floor(Date.now() / 1000), from: OWNER, chat: { id: OWNER.id, type: "private" }, text, ...change } });
  for (const give of telegram.wait.splice(0)) give();
}
const texts = () => telegram.sent.filter(({ method }) => method === "sendMessage").map(({ text }) => text);
const told = (part) => until(async () => texts(), (list) => list.some((text) => text.includes(part)));

async function linked(core) {
  Object.assign(telegram, { updates: [], sent: [], seen: [], wait: [], next: 1 });
  await call(core, "connect_phone", { key: KEY });
  const { code, person } = await call(core, "phone");
  assert.match(code, /^[A-Z2-9]{4}-[A-Z2-9]{4}$/);
  assert.equal(person, "");
  write("/start");
  write(`/start ${code.replace("-", "").toLowerCase()}`);
  await told("This phone can now write to your bots");
}

await test("only the linked phone reaches a bot, and the answer goes back to it", async ({ server: core }) => {
  const [nova, rex] = await crew(core, "Nova", "Rex");
  await linked(core);
  assert.equal((await call(core, "phone")).person, "Sam");
  write("hello from the bus");
  await until(() => turns(core, nova), (list) => list.length === 1 && ended(list));
  await told("Nova: ");
  assert.equal((await turns(core, nova))[0].origin, "phone");
  assert.ok(telegram.sent.some(({ method, message_id }) => method === "setMessageReaction" && message_id === 3));
  const before = telegram.sent.length;
  write("hello", { from: { id: 6, is_bot: false, first_name: "Eve" }, chat: { id: 6, type: "private" } });
  write("hello", { chat: { id: -7, type: "group" } });
  write("Rex, hi there");
  const [turn] = await until(() => turns(core, rex), (list) => list.length === 1 && ended(list));
  assert.equal(turn.prompt, "hi there");
  await told("Rex: ");
  assert.equal((await turns(core, nova)).length, 1);
  assert.ok(telegram.sent.slice(before).every(({ chat_id }) => chat_id === OWNER.id), "a stranger gets no answer");
  write("a text of someone else", { forward_origin: { type: "user" } });
  await told("forwarded messages");
  write("again");
  await until(() => turns(core, rex), (list) => list.length === 2 && ended(list), "the last bot gets a text with no name");
});

await test("an action from the phone waits for a yes in Crewdy, and Telegram does not get the action", async ({ server: core }) => {
  const [nova] = await crew(core, "Nova");
  await linked(core);
  write("run npm install left-pad");
  const { approvals: [approval] } = await until(() => call(core, "view"), (view) => view.approvals.length === 1);
  await told("Nova needs your approval in Crewdy for its next step.");
  assert.equal(texts().some((text) => text.includes("left-pad")), false);
  write("yes");
  write("allow it");
  await until(() => turns(core, nova), (list) => list.length === 3);
  assert.equal((await call(core, "view")).approvals.length, 1, "a message is no yes");
  await call(core, "decide_approval", { id: approval.id, decision: "refuse" });
  await until(() => turns(core, nova), (list) => list.length === 3 && ended(list));
});

await test("Remember from the phone waits for a yes, and the same words at the computer do not", async ({ server: core }) => {
  const [nova] = await crew(core, "Nova");
  await linked(core);
  await call(core, "send_prompt", { bot: nova, text: "I drink green tea each day" });
  await until(() => turns(core, nova), (list) => list.length === 1 && ended(list));
  // An old quote of the person must not make the words of the phone a yes.
  const remember = (text, evidence) => `Remember that ${text}\n${tool("remember", { text, evidence })}`;
  write(remember("I like tea", "I drink green tea"));
  await until(() => turns(core, nova), (list) => list.length === 2 && ended(list));
  write(remember("I like green coffee", "that I like green coffee"));
  await until(() => turns(core, nova), (list) => list.length === 3 && ended(list));
  await call(core, "send_prompt", { bot: nova, text: remember("I like water", "that I like water") });
  await until(() => turns(core, nova), (list) => list.length === 4 && ended(list));
  const memories = await call(core, "list_memories", { bot: nova });
  assert.deepEqual(memories.map(({ text, confirmed }) => [text, confirmed]).sort(), [["I like green coffee", false], ["I like tea", false], ["I like water", true]]);
});

await test("old messages do not run and are no wrong codes, and Remove ends the work of the phone", async ({ server: core }) => {
  const [nova] = await crew(core, "Nova");
  Object.assign(telegram, { updates: [], sent: [], wait: [], next: 1 });
  const old = { date: Math.floor(Date.now() / 1000) - 2 * 60 * 60 };
  for (let n = 0; n < 6; n += 1) write("hello?", old);
  await call(core, "connect_phone", { key: KEY });
  const { code } = await call(core, "phone");
  write(code);
  await until(() => call(core, "phone"), (phone) => phone.person === "Sam");
  write("Delete the old notes", old);
  await told("Crewdy was closed when you wrote “Delete the old notes”.");
  assert.equal((await turns(core, nova)).length, 0);
  write("slow");
  await until(() => turns(core, nova), (list) => list.at(-1)?.status === "working");
  await call(core, "remove_phone");
  const [turn] = await until(() => turns(core, nova), ended);
  assert.equal(turn.status, "interrupted");
  const log = await call(core, "audit_page", {});
  for (const what of ["Connect a Telegram bot", "Link a phone", "Remove the phone"]) assert.ok(JSON.stringify(log).includes(what), what);
});

await test("wrong codes end the code, and Remove ends the access and deletes the key", async ({ page, server: core }) => {
  const [nova] = await openCrew(page, core, "Nova");
  await assert.rejects(call(core, "connect_phone", { key: "no" }), /not a key/);
  await assert.rejects(call(core, "connect_phone", { key: `9${KEY}` }), /does not know this key/);
  Object.assign(telegram, { updates: [], sent: [], wait: [], next: 1 });
  await call(core, "connect_phone", { key: KEY });
  for (let n = 0; n < 5; n += 1) write("AAAA-AAAA");
  const { problem } = await until(() => call(core, "phone"), (phone) => phone.code === "" && phone.problem);
  assert.match(problem, /too many wrong codes/);
  await call(core, "new_phone_code");
  const fresh = await call(core, "phone");
  assert.deepEqual([fresh.code.length > 0, fresh.problem], [true, ""]);
  await linked(core);
  await call(core, "send_prompt", { bot: nova, text: "typed here" });
  await until(() => turns(core, nova), (list) => list.length === 1 && ended(list));
  assert.equal(texts().some((text) => text.startsWith("Nova: ")), false, "an answer to the computer stays there");
  await call(core, "remove_phone");
  assert.equal((await call(core, "phone")).name, "");
  const { readFileSync } = await import("node:fs");
  assert.equal(readFileSync(`${core.data}/test-secrets.json`, "utf8").includes(KEY), false);
  assert.equal(readFileSync(`${core.data}/crewdy.db`).includes(KEY), false);
  write("still there?");
  await new Promise((resolve) => setTimeout(resolve, 1500));
  assert.equal((await turns(core, nova)).length, 1);
  await shot(page, "phone-removed");
});
