// The commands of the apps, the outside agents, and the setup of other agents, as the core gives them.
const appStore = { connected: [], catalog: [], sources: [], next: {}, outside: [], setup: [], wait: 0 };
const mockApp = (id) => {
  const app = appStore.connected.find((item) => item.id === id);
  if (!app) throw "Crewdy has no such app";
  return app;
};
// The three small tools that the test app of the real server has too.
const NOTE_TOOLS = [["list_notes", "Lists the notes.", true, ""], ["add_note", "Adds a note.", false, ""], ["delete_note", "Deletes a note.", false, "delete"]]
  .map(([name, description, says_read, always]) => ({ name, description, class: "write", says_read, always, off_for: [] }));
// What the next connection of each app gives, or a connected app.
function openApp(app) {
  const missing = app.secrets.some((name) => !app.saved.includes(name));
  if (missing) return Object.assign(app, { state: "secrets", problem: "" });
  if (app.local && app.approved !== app.place) return Object.assign(app, { state: "approve" });
  const next = appStore.next[app.id]?.shift() ?? { state: "connected", problem: "" };
  Object.assign(app, next);
  if (app.state === "connected" && !app.tools.length) app.tools = structuredClone(NOTE_TOOLS);
  return app;
}
const appView = ({ approved, ...app }) => structuredClone(app);
function newApp(change) {
  const base = change.name.toLowerCase().replace(/[^a-z0-9]+/g, "-");
  const id = appStore.connected.some((item) => item.id === base) ? `${base}-2` : base;
  const app = { id, description: "", icon: "", source: "", local: false, place: "", folder: "", state: "", problem: "", secrets: [], saved: [], bots: [], tools: [], ...change };
  appStore.connected.push(app);
  return app;
}
const isWeb = (place) => /^https?:\/\//.test(place);
const slowly = async (run) => { await wait(appStore.wait); return run(); };
Object.assign(mockSettings, { setup_skills: false, setup_memory: false, setup_servers: false });
Object.assign(commands, {
  list_apps: () => structuredClone({ connected: appStore.connected.map(appView), sources: appStore.sources,
    catalog: appStore.catalog.map(({ servers, ...card }) => ({ ...card, connected: appStore.connected.filter((app) => app.card === `${card.source}|${card.folder}`).map((app) => app.id) })) }),
  add_connection: ({ name, place, secrets }) => slowly(() => {
    if (/sk-/.test(place)) throw "Leave the key out of this text. Crewdy asks for it in a field that stays secret.";
    return appView(openApp(newApp({ name, place, local: !isWeb(place), secrets: secrets ?? [] })));
  }),
  connect_app: ({ source, folder }) => slowly(() => {
    const card = appStore.catalog.find((item) => item.source === source && item.folder === folder);
    return card.places.map((place, at) => appView(openApp(newApp({ name: card.places.length > 1 ? `${card.name} ${at + 1}` : card.name, description: card.description, icon: card.icon, place,
      local: !place.includes("://"), card: `${source}|${folder}`, source: `${appStore.sources[0].place}, ${folder}` }))));
  }),
  approve_app: ({ app: id, place }) => slowly(() => {
    const app = mockApp(id);
    if (app.place !== place) throw "The command changed. Look at it again.";
    return appView(openApp(Object.assign(app, { approved: place, problem: "" })));
  }),
  reconnect_app: ({ app }) => slowly(() => appView(openApp(mockApp(app)))),
  sign_in_app: ({ app: id }) => slowly(() => { mockApp(id); if (appStore.signInError) throw appStore.signInError; }),
  stop_sign_in: ({ app }) => { mockApp(app); },
  set_app_secret: ({ app: id, name, value }) => slowly(() => {
    const app = mockApp(id);
    const extra = name === "Access token" && !app.local;
    if (!app.secrets.includes(name) && !extra) throw "This app needs no such key";
    app.saved = [...app.saved.filter((item) => item !== name), ...(value ? [name] : [])];
    app.secrets = [...app.secrets.filter((item) => item !== name || !extra), ...(value && extra ? [name] : [])];
    return appView(openApp(app));
  }),
  remove_connection: ({ app: id }) => { mockApp(id); appStore.connected = appStore.connected.filter((app) => app.id !== id); },
  set_app_bot: async ({ app: id, bot: who, on }) => { if (window.mockAppError) throw window.mockAppError; await window.mockBotWait; mockApp(id).bots = [...mockApp(id).bots.filter((item) => item !== who), ...(on ? [who] : [])]; },
  set_bot_tool: ({ app, tool, bot: who, on }) => { const found = mockApp(app).tools.find((item) => item.name === tool); found.off_for = [...found.off_for.filter((item) => item !== who), ...(on ? [] : [who])]; },
  set_tool_class: ({ app, tool, class: level }) => { if (!["read", "write"].includes(level)) throw "Use read or write"; mockApp(app).tools.find((item) => item.name === tool).class = level; },
  add_app_source: ({ place }) => slowly(() => {
    if (place.startsWith("/no")) throw "This computer has no such folder";
    if (appStore.sources.some((item) => item.place === place)) throw "You have this app source already";
    mockSource({ place });
    if (appStore.offers) mockCatalog(appStore.offers);
  }),
  remove_app_source: ({ id }) => { appStore.sources = appStore.sources.filter((item) => item.id !== id); appStore.catalog = appStore.catalog.filter((card) => card.source !== id); },
  refresh_app_sources: () => slowly(() => {}),
  list_outside_agents: () => structuredClone(appStore.outside),
  add_outside_agent: ({ name, level, bots }) => {
    if (appStore.outside.some((agent) => agent.name === name)) throw "You have an outside agent with this name";
    appStore.outside.push({ id: (lastId += 1), name, level, bots, on: true, created: now(), used: 0 });
    const secret = "test-secret-0123456789";
    return { token: secret, claude: `claude mcp add crewdy --scope user -e CREWDY_TOKEN=${secret} -- '/Applications/Crewdy.app/Contents/MacOS/crewdy' mcp`,
      codex: `codex mcp add crewdy --env CREWDY_TOKEN=${secret} -- '/Applications/Crewdy.app/Contents/MacOS/crewdy' mcp` };
  },
  set_outside_agent: ({ id, level, bots, on }) => { Object.assign(appStore.outside.find((agent) => agent.id === id), { level, bots, on }); },
  remove_outside_agent: ({ id }) => { appStore.outside = appStore.outside.filter((agent) => agent.id !== id); },
  scan_existing_setup: () => structuredClone(appStore.setup.filter((item) => mockSettings[{ skill: "setup_skills", memory: "setup_memory", server: "setup_servers" }[item.kind]])
    .map((item) => {
      const app = appStore.connected.find((known) => known.origin === item.key);
      return item.kind === "server" ? { ...item, app: app?.id ?? "", bots: app?.bots ?? [] } : item;
    })),
  set_existing_setup: ({ key, bots }) => slowly(() => {
    const item = appStore.setup.find((known) => known.key === key);
    if (item.problem) throw item.problem;
    if (item.kind !== "server") { item.bots = bots; return; }
    const app = appStore.connected.find((known) => known.origin === key) ?? openApp(newApp({ name: item.name, place: item.place, local: !isWeb(item.place), source: item.agent, origin: key }));
    app.bots = bots;
  }),
});
// What is there already. Each one returns its ID.
window.mockApps = () => appStore;
window.mockConnected = (change) => {
  const app = newApp({ place: "https://notes.example.com/mcp", tools: structuredClone(NOTE_TOOLS), state: "connected", ...change });
  if (app.local && app.state === "connected") app.approved = app.place;
  mockEmit("changed");
  return app.id;
};
window.mockAppChange = (id, change) => { Object.assign(mockApp(id), change); mockEmit("changed"); };
window.mockSource = (change) => { appStore.sources.push({ id: (lastId += 1), place: "/Users/me/my-apps", commit: "", problem: "", ...change }); return lastId; };
window.mockCatalog = (cards) => {
  const source = appStore.sources[0]?.id ?? mockSource({});
  appStore.catalog.push(...cards.map((card) => ({ source, folder: `apps/${card.name.toLowerCase()}`, description: "", icon: "", categories: [], keywords: [], prompts: [], requirements: [], limitations: [], problem: "",
    places: [`https://${card.name.toLowerCase()}.example.com/mcp`], local: card.places?.some((place) => !place.includes("://")) ?? false, ...card })).sort((a, b) => a.name.localeCompare(b.name)));
  mockEmit("changed");
};
window.mockOutside = (change) => { appStore.outside.push({ id: (lastId += 1), name: "Claude Code", level: "ask", bots: ["NOVA"], on: true, created: now(), used: 0, ...change }); return lastId; };
window.mockSetup = (items) => { appStore.setup = items.map((item) => ({ key: `${item.kind}:${item.agent}:${item.name}`, path: "", place: "", app: "", bots: [], problem: "", ...item })); };
