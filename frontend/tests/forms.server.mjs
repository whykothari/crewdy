// A PDF form that a bot fills in, with the real core and the test agent.
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import assert from "node:assert/strict";
import { serveNotes } from "./notes-app.mjs";
import { act, allow, call, ended, openCrew, say, shot, test, tool, turns, typed, until } from "./server-kit.mjs";

// The smallest form: a name with a label, and a box with a mark.
function form() {
  const place = (y) => `/Type/Annot/Subtype/Widget/F 4/P 3 0 R/Rect[100 ${y} 300 ${y + 20}]`;
  const parts = ["<</Type/Catalog/Pages 2 0 R/AcroForm<</Fields[4 0 R 5 0 R]/DA(/Helv 0 Tf 0 g)>>>>", "<</Type/Pages/Kids[3 0 R]/Count 1>>",
    "<</Type/Page/Parent 2 0 R/MediaBox[0 0 400 300]/Annots[4 0 R 5 0 R]>>", `<<${place(200)}/FT/Tx/T(name)/TU(Full name)/V(Old name)>>`,
    `<<${place(150)}/FT/Btn/T(pets)/TU(Pets)/AS/Off/AP<</N<</Yes 6 0 R>>>>>>`, "<</Type/XObject/Subtype/Form/BBox[0 0 20 20]/Length 14>>stream\n4 4 12 12 re f\nendstream"];
  let out = "%PDF-1.4\n";
  const places = parts.map((body, index) => { const at = out.length; out += `${index + 1} 0 obj${body}endobj\n`; return at; });
  const table = out.length;
  out += `xref\n0 7\n0000000000 65535 f \n${places.map((at) => `${String(at).padStart(10, "0")} 00000 n \n`).join("")}trailer<</Size 7/Root 1 0 R>>\nstartxref\n${table}\n%%EOF`;
  return Buffer.from(out);
}
const FORM = form();
const filesOf = (server, bot) => path.join(server.data, "bots", bot, "files");
// A bot has its folder after its first turn, and the form is there before it.
const give = (server, bot) => { mkdirSync(filesOf(server, bot), { recursive: true }); writeFileSync(path.join(filesOf(server, bot), "rent.pdf"), FORM); };
const last = async (server, bot) => (await until(() => turns(server, bot), ended)).at(-1);
const answers = { file: "attached/rent.pdf", values: { name: "Sam Smith", pets: true } };

await test("a bot fills in a form only after the person looked at it and clicked yes", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  await page.setInputFiles("#attach-file", { name: "rent.pdf", mimeType: "application/pdf", buffer: FORM });
  await page.waitForSelector(".chip-name >> text=rent.pdf");
  await typed(page, tool("pdf_fields", { file: "attached/rent.pdf" }));
  const { answer } = await last(server, nova);
  for (const words of ["Full name", "Old name", "yes or no"]) assert.ok(answer.includes(words), `${words} is not in ${answer}`);

  const folder = filesOf(server, nova);
  const filled = path.join(folder, "rent (filled).pdf");
  await typed(page, tool("pdf_fill", answers));
  await page.waitForSelector(".approval >> text=Fill in a form");
  assert.equal(await page.textContent(".approval-detail"), "rent (filled).pdf\n\nFull name (name): Sam Smith (before: Old name)\nPets (pets): yes");
  assert.equal(existsSync(filled), false);
  await page.click(".approval >> text=Show the filled form");
  const [line] = await until(() => server.log.filter((line) => line.startsWith("show in folder: ")), (lines) => lines.length === 1);
  const seen = readFileSync(line.slice("show in folder: ".length));
  await shot(page, "forms-approval");
  await page.click(".approval >> text=Allow once");
  await page.waitForSelector('.made .file-chip[title="rent (filled).pdf"]');
  assert.deepEqual(readFileSync(filled), seen);
  assert.deepEqual(seen.subarray(0, FORM.length), FORM);
  assert.deepEqual(readFileSync(path.join(folder, "attached/rent.pdf")), FORM);
  await shot(page, "forms-filled");

  const again = await say(server, nova, tool("pdf_fields", { file: "rent (filled).pdf" }));
  assert.match(again.answer, /Sam Smith/);
});

await test("a refused form leaves no file, and a wrong answer asks nobody", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  give(server, nova);
  const wrong = await say(server, nova, tool("pdf_fill", { file: "rent.pdf", values: { pets: "two cats", age: 3 } }));
  assert.match(wrong.answer, /no field “age”.*“pets” takes yes or no/);
  const { approval, turn } = await act(server, nova, "pdf_fill", { ...answers, file: "rent.pdf" }, "refuse");
  assert.equal(approval.glance, false, "a file needs a closer look than the island gives");
  assert.ok(ended([turn]));
  assert.equal(existsSync(path.join(filesOf(server, nova), "rent (filled).pdf")), false);
  assert.deepEqual(readdirSync(path.join(server.data, "bots", nova, "forms/waiting")), []);
});

await test("a card warns when a filled form is not the one that the person said yes to", async ({ page, server }) => {
  const notes = await serveNotes();
  try {
    const [nova] = await openCrew(page, server, "Nova");
    const app = await call(server, "add_connection", { name: "Notes", place: notes.url });
    await call(server, "set_app_bot", { app: app.id, bot: nova, on: true });
    const filled = path.join(filesOf(server, nova), "rent (filled).pdf");
    give(server, nova);
    await act(server, nova, "pdf_fill", { ...answers, file: "rent.pdf" }, "once");
    const form = readFileSync(filled);
    const other = "%PDF-1.4 another form";

    // The file changes while the person looks at the card.
    await call(server, "send_prompt", { bot: nova, text: tool("notes__add_note", { text: filled }) });
    const { approvals: [first] } = await until(() => call(server, "view"), (view) => view.approvals.length === 1);
    assert.deepEqual(first.warnings, []);
    writeFileSync(filled, other);
    await allow(server);
    assert.match((await last(server, nova)).answer, /changed while the person looked/);
    writeFileSync(filled, form);

    // A rule holds only for the right file.
    await act(server, nova, "notes__add_note", { text: filled }, "always");
    await say(server, nova, tool("notes__add_note", { text: filled }));
    assert.deepEqual(notes.app.notes, ["Buy milk", filled, filled]);
    writeFileSync(filled, other);
    await call(server, "send_prompt", { bot: nova, text: tool("notes__add_note", { text: filled }) });
    await page.waitForSelector(".approval >> text=is not the form that you said yes to");
    assert.equal(await page.isVisible("text=Always allow this"), false);
    await shot(page, "forms-changed");
    await allow(server, "refuse");
    await last(server, nova);
    assert.equal(notes.app.notes.length, 3);
  } finally { notes.close(); }
});
