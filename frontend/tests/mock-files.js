// The files of the test double: what a prompt brings, what a bot made, and the models of the agents.
const waitingFiles = new Map();
const botFiles = {};
const FILE_KINDS = [["iVBORw0KGgo", "picture"], ["JVBERi0", "pdf"]];
function keepFile(owner, file) {
  const kept = { time: now(), size: 2048, kind: "text", text: "", data: "", name: file.path.split("/").at(-1), ...file };
  botFiles[owner] = [kept, ...(botFiles[owner] ?? []).filter((other) => other.path !== kept.path)];
  const { text, data, ...shown } = kept;
  return shown;
}
function attachedFiles(owner, ids = [], again = null) {
  if (again) return turnsOf(views.page).find((turn) => turn.id === again).attached;
  return ids.map((id) => {
    const { name, kind, size, data } = waitingFiles.get(id);
    waitingFiles.delete(id);
    return keepFile(owner, { path: `attached/${name}`, kind, size, data: kind === "picture" ? `data:image/png;base64,${data}` : "" });
  });
}
const fileOf = (owner, path) => {
  const file = botFiles[owner]?.find((file) => file.path === path);
  if (!file) throw `${path} is not in the folder of this bot any more`;
  return file;
};
const model = (id, name, efforts, change = {}) => ({ id, name, about: "", efforts, effort: "", is_default: false, ...change });
const EFFORTS = ["low", "medium", "high", "xhigh", "max"];
let agentLists = {
  claude: [model("", "Default (recommended)", EFFORTS, { is_default: true }), model("opus", "Opus", EFFORTS), model("haiku", "Haiku", [])],
  codex: [model("gpt-6.3-astra", "GPT-6.3-Astra", EFFORTS.slice(0, 3), { is_default: true })],
};
window.mockModels = (change) => { agentLists = { ...agentLists, ...change }; };
Object.assign(commands, {
  attach_file: async ({ name, data }) => {
    if (window.mockSlowFile) await window.mockSlowFile;
    const kind = FILE_KINDS.find(([start]) => data.startsWith(start))?.[1] ?? "text";
    if (kind === "text" && atob(data).includes("\0")) throw `Crewdy cannot attach ${name}. Use a PNG, JPEG, GIF, or WebP picture, a PDF, or a text file.`;
    const id = `draft-${waitingFiles.size + 1}`;
    waitingFiles.set(id, { id, name, kind, size: atob(data).length, data });
    return { id, name, kind, size: atob(data).length };
  },
  drop_attachment: ({ id }) => { waitingFiles.delete(id); },
  bot_files: ({ bot }) => (botFiles[bot] ?? []).filter((file) => !file.path.startsWith("attached/")).map(({ text, data, ...file }) => file).slice(0, 12),
  view_file: ({ bot, path }) => {
    const { text, data, ...file } = fileOf(bot, path);
    return { file, data, text, cut: text.length > 20_000 };
  },
  show_file: ({ bot, path }) => { fileOf(bot, path); },
  show_approval_file: () => {},
  save_file: ({ bot, path }) => `/Users/me/Downloads/${fileOf(bot, path).name}`,
  list_models: async ({ harness }) => {
    await wait(20);
    if (!agentLists[harness]) throw "The agent did not answer";
    return structuredClone(agentLists[harness]);
  },
  set_model: ({ bot: id, model, effort }) => { Object.assign(bot(id), { model, effort }); },
});
window.mockDrafts = () => [...waitingFiles.keys()];
// A picture with a plain drawing, so a test can see it.
window.mockPicture = (color = "#4767BC", width = 640, height = 400) => {
  const canvas = Object.assign(document.createElement("canvas"), { width, height });
  const ink = canvas.getContext("2d");
  ink.fillStyle = "#F4EFE6"; ink.fillRect(0, 0, width, height);
  ink.fillStyle = color; ink.beginPath(); ink.arc(width / 2, height / 2, height / 3, 0, 7); ink.fill();
  return canvas.toDataURL("image/png");
};
// Ends the open turn of a chat, with the files that its bot made.
window.mockMade = (chat, answer, files) => {
  const owner = leadOf(chat);
  endTurn(chat, { status: "done", answer, made: files.map((file) => keepFile(owner, file)) });
  mockEmit("changed");
};
window.mockGone = (owner, path) => { botFiles[owner] = botFiles[owner].filter((file) => file.path !== path); };
