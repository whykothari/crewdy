// The import of bots, shared chats, and bug reports. It follows import.rs, share.rs, and bugs.rs.
Object.assign(mockSettings, { bug_reports: true });
window.mockImport = [
  { name: "Trip planner", role: "Plans trips", instructions: "Ask for the dates first.\nThen show three plans.", notes: ["Crewdy hears only English letters, so “Trip-planner (2)” is now “Trip planner”"],
    memories: ["I eat no nuts", "I like window seats"], apps: ["Gmail", "Calendar"],
    routines: [{ name: "Fares", instruction: "Look for cheaper flights", schedule: "0 9 * * *", guessed: true }, { name: "Packing", instruction: "Make my packing list", schedule: "30 7 * * fri", guessed: false }] },
  { name: "Inbox helper", role: "", instructions: "Sort my mail.", notes: [], memories: [], routines: [], apps: [] }];
// The private details that the core finds in a chat: [kind, text, mark].
window.mockDetails = [];
const crash = { text: "" };
window.mockCrash = (text) => { crash.text = text; views.crashed = true; mockEmit("changed"); };
const isProjects = (text) => { try { return JSON.parse(text).every((project) => typeof project.prompt_template === "string"); } catch { return false; } };
Object.assign(commands, {
  preview_import: async ({ from, text, harness }) => {
    if (!text.trim()) throw "Pick a file or paste a text first";
    if (!(from === "codex" || (from === "claude" && isProjects(text)))) {
      if (!harness) throw "Pick an agent first";
      await new Promise((resolve) => setTimeout(resolve, window.mockReadMs ?? 20));
    }
    if (!mockImport.length) throw "Crewdy found no assistant in this text";
    return structuredClone(mockImport);
  },
  apply_import: ({ bots, harness }) => {
    if (window.mockImportError) throw window.mockImportError;
    return bots.map((bot) => {
      const id = commands.add_bot({ name: bot.name, harness });
      views.bots.find((item) => item.id === id).role = bot.role;
      for (const routine of bot.routines) commands.save_routine({ routine: { ...routine, bot: id, on: false } });
      return id;
    });
  },
  share_preview: async ({ chat, hide }) => {
    if (window.mockPreviewError) throw window.mockPreviewError;
    const turns = structuredClone(turnsOf(chat).filter((turn) => turn.status !== "note" && (turn.prompt || turn.answer)));
    if (!turns.length) throw "This chat has no finished message";
    const shown = turns.map(({ id, bot, prompt, answer, calls }) => ({ id, prompt, answer, author: "Person", bot: views.bots.find((item) => item.id === bot)?.name ?? "Deleted bot",
      calls: calls.map(({ name, input, output }) => `${name}: ${input}${output ? `\n\n${output}` : ""}`) }));
    const places = (text, words) => shown.filter((turn) => words(turn).some((part) => part.includes(text))).map((turn) => turn.id);
    const details = mockDetails.map(([kind, text, mark]) => ({ kind, text, mark, turns: places(text, (turn) => [turn.prompt, turn.answer]), tools: places(text, (turn) => turn.calls) }));
    const hidden = (text) => details.filter((detail) => (hide ?? [detail.text]).includes(detail.text)).reduce((out, { text: found, mark }) => out.replaceAll(found, mark), text);
    const clean = (turn) => ({ ...turn, prompt: hidden(turn.prompt), answer: hidden(turn.answer), calls: turn.calls.map(hidden) });
    await new Promise((resolve) => setTimeout(resolve, window.mockPreviewWaits?.shift() ?? 0));
    return { name: hidden(views.bots.find((item) => item.id === chat)?.name ?? chat), turns: shown.map(clean), details };
  },
  share_chat: ({ turns }) => {
    if (!turns.length) throw "Pick one message or more";
    if (window.mockShareError) throw window.mockShareError;
    return "/Users/me/Downloads/Crewdy Nova chat.html";
  },
  build_report: ({ steps }) => {
    if (!steps.trim() && !crash.text) throw "Write what went wrong first";
    const part = (title, text) => (text ? `### ${title}\n\n\`\`\`text\n${text}\n\`\`\`\n\n` : "");
    return { title: (crash.text || steps).split("\n")[0], body: `${part("Error", crash.text)}${part("What I did", steps.trim())}### Versions\n\n- Crewdy 0.2.0\n- macOS 27.0 (aarch64)\n- Claude Code 2.1.0` };
  },
  send_report: ({ report }) => {
    if (!report.title.trim()) throw "Write a title first";
    if (report.body.length > 6000) throw "This report is too long for GitHub. Make it shorter.";
    commands.forget_crash();
  },
  forget_crash: () => { crash.text = ""; views.crashed = false; },
});
