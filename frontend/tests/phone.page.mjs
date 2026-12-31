// The Phone settings and the messages from the phone, with the fake bridge.
import assert from "node:assert/strict";
import { test, shot, invoked, openPane } from "./page-kit.mjs";

const key = `123456:${"a".repeat(35)}`;

await test("the person links a phone with a key and a code", async (page) => {
  await openPane(page, "Phone");
  await page.waitForSelector("text=Write to your bots from your phone");
  await shot(page, "phone-start");
  await page.fill("[data-key=phone-key]", "hello");
  await page.click("#settings-body >> text=Connect");
  await page.waitForSelector("#settings-status >> text=This is not a key");
  assert.equal(await page.inputValue("[data-key=phone-key]"), "hello");
  assert.equal(await page.getAttribute("[data-key=phone-key]", "type"), "password");
  await page.fill("[data-key=phone-key]", key);
  await page.press("[data-key=phone-key]", "Enter");
  await page.waitForSelector(".phone-code >> text=K7QM-92XD");
  assert.equal(await page.isVisible("[data-key=phone-key]"), false);
  await shot(page, "phone-code");
  await page.evaluate(() => mockPhone({ person: "Sam", code: "" }));
  await page.waitForSelector("text=Sam can write to your bots.");
  await page.click("text=Send me notices too");
  await page.waitForFunction(() => calls.some(([name]) => name === "set_phone_notices"));
  assert.deepEqual(await invoked(page, "set_phone_notices"), [{ on: true }]);
  await page.evaluate(() => mockPhone({ problem: "Telegram does not know this key. Copy it again from @BotFather." }));
  await page.waitForSelector("#settings .problem");
  await shot(page, "phone-linked");
  await page.click("#settings-body >> text=Remove");
  await page.click("#confirm-ok");
  await page.waitForSelector("text=Write to your bots from your phone");
  assert.equal((await invoked(page, "remove_phone")).length, 1);
});

await test("a message from the phone says where it came from", async (page) => {
  await page.evaluate(() => { mockState().history.NOVA.push({ time: 1762885000, prompt: "Did the parcel come?", answer: "Yes, at 11.", answered: 1762885004, origin: "phone" }); mockEmit("changed"); });
  await page.waitForSelector(".from-phone");
  assert.equal(await page.textContent(".turn:last-child .bubble.you"), "Did the parcel come?");
  await shot(page, "phone-turn");
});
