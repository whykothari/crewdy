// The commands for the access of bots, the usage, the checks, and the voice extras. mock.js comes first.
const defaultSandbox = () => ({ preset: "strict", sites: ["github.com", "pypi.org"], folders: [] });
Object.assign(mockSettings, { follow_up_seconds: 8, cut_in: true, sandbox: defaultSandbox() });
const LEVELS = ["strict", "standard", "open"];
const sandboxes = {};
const showLevels = () => { for (const bot of views.bots) bot.sandbox = (sandboxes[bot.id] ?? mockSettings.sandbox).preset; };
showLevels();
const addBot = commands.add_bot;
commands.add_bot = (args) => { const id = addBot(args); showLevels(); return id; };
// The same lines as sandbox::opens in the core.
function opens(old, next) {
  const lines = [];
  if (LEVELS.indexOf(next.preset) > LEVELS.indexOf(old.preset)) lines.push(next.preset === "open" ? "Commands can read your files and reach every web site." : "Commands can reach the web sites on the list.");
  if (next.preset === "standard") lines.push(...next.sites.filter((site) => !old.sites.includes(site)).map((site) => `Commands can reach ${site}.`));
  for (const { path, write } of next.folders) {
    const before = old.folders.find((folder) => folder.path === path);
    if (!before || (write && !before.write)) lines.push(`The bot can ${write ? "change files in" : "read"} ${path}.`);
  }
  return lines;
}
const plans = [
  { id: "claude", name: "Claude Code", plan: "max", limits: [{ name: "5 hours", used: 12, resets: 1762891200 }, { name: "Week", used: 62.4, resets: 1763236800 }, { name: "Week, Opus", used: 93, resets: 1763236800 }], problem: "", checked: 1762884000 }];
const checkLines = [
  { id: "agent:claude", name: "Claude Code", status: "ready", detail: "Signed in. 2.1.0", fix: "" },
  { id: "agent:codex", name: "Codex", status: "needs", detail: "Not logged in", fix: "Run codex login in a terminal, then check again." },
  { id: "agent:antigravity", name: "Antigravity", status: "optional", detail: "Not on this computer", fix: "Install Antigravity from antigravity.google, then check again." },
  { id: "microphone", name: "Microphone", status: "needs", detail: "macOS does not let Crewdy hear", fix: "Open System Settings, Privacy & Security, Microphone, and turn on Crewdy." },
  { id: "models", name: "Speech models", status: "ready", detail: "On this computer", fix: "" },
  { id: "bot:NOVA", name: "Nova", status: "ready", detail: "Ready for typed and spoken prompts", fix: "" },
  { id: "bot:GROK", name: "Grok", status: "optional", detail: "It answers typed prompts, and has no wake name yet", fix: "Teach the wake name on its page." }];
window.mockPlans = plans;
window.mockChecks = checkLines;
window.mockProbes = [
  { id: "write", name: "Write in its own folder", status: "ready", detail: "It works", fix: "" },
  { id: "read", name: "Read a private file of Crewdy", status: "ready", detail: "The sandbox blocked it", fix: "" },
  { id: "reach", name: "Reach example.com", status: "needs", detail: "The command got through", fix: "" }];
Object.assign(commands, {
  sandbox: ({ bot: id }) => structuredClone({ own: sandboxes[id] ?? null, all: mockSettings.sandbox }),
  set_sandbox: ({ bot: id, sandbox, yes }) => {
    const wrong = sandbox?.sites.find((site) => !/^(\*\.)?[a-z0-9-]+(\.[a-z0-9-]+)+$/.test(site));
    if (wrong) throw `Use a site such as example.com or *.example.com, not ${wrong}`;
    if (sandbox?.folders.some(({ path }) => path.includes(".ssh"))) throw "~/.ssh holds keys or private data. Pick a smaller folder.";
    const opened = opens(sandboxes[id] ?? mockSettings.sandbox, sandbox ?? mockSettings.sandbox);
    if (opened.length && !yes) return opened;
    if (!id) mockSettings.sandbox = structuredClone(sandbox);
    else if (sandbox) sandboxes[id] = structuredClone(sandbox);
    else delete sandboxes[id];
    showLevels();
    return [];
  },
  test_sandbox: async () => {
    await wait(window.mockTestMs ?? 20);
    if (window.mockTestError) throw window.mockTestError;
    return structuredClone(mockProbes);
  },
  reset_computer: () => {},
  pick_folder: () => window.mockFolder ?? null,
  usage: async () => { await wait(20); return structuredClone(plans); },
  run_checks: async () => { await wait(20); return structuredClone(checkLines); },
  replace_voice_model: () => { views.models_fetch = { done: 0, total: 0, problem: "" }; },
  fetch_models: () => { views.models_fetch = { done: 0, total: 0, problem: "" }; },
  stop_speaking: () => { views.speaking = null; },
});
