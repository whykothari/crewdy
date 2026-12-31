// The card of a filled form, with the fake bridge.
import assert from "node:assert/strict";
import { ask, invoked, shot, test } from "./page-kit.mjs";

for (const scheme of ["light", "dark"]) {
  await test(`a filled form shows its values and its file before the yes, in the ${scheme}`, Object.assign(async (page) => {
    await ask(page, "Fill in the rental form");
    await page.evaluate(() => {
      const detail = "rental application (filled).pdf\n\nFull name: Sam Smith\nMove-in date: 1 February 2027\nPeople: 2 (before: 1)\nPets: no\nWhy this flat: Close to my work.\n    Quiet street.";
      mockAsk("NOVA", detail, { tool: "pdf_fill", title: "Fill in a form", has_file: true, rule: null, input: '{"file":"rental application.pdf"}' });
    });
    await page.waitForSelector(".approval");
    assert.deepEqual(await page.$$eval(".approval button", (nodes) => nodes.map((node) => node.textContent)), ["Show the filled form", "Refuse", "Allow once"]);
    assert.match(await page.textContent(".approval-say"), /^Click to allow this one/);
    await shot(page, `forms-card-${scheme}`);
    await page.click(".approval-file");
    const id = await page.evaluate(() => mockState().approvals[0].id);
    assert.deepEqual(await invoked(page, "show_approval_file"), [{ id }]);
    assert.ok(await page.isVisible(".approval"), "the card waits until the person decides");
    await page.click(".approval >> text=Allow once");
    await page.waitForFunction(() => !document.querySelector(".approval"));
  }, { size: { width: 1180, height: 720 }, scheme }));
}
