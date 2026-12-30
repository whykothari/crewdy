// The browser of a bot in the test double: one page picture, the steps of the person, and the sign-ins.
const mockPages = {};
window.mockLesson = (change) => Object.values(mockPages).forEach((page) => Object.assign(page, change));
const PICTURE = () => {
  const canvas = Object.assign(document.createElement("canvas"), { width: 1280, height: 800 });
  const ink = canvas.getContext("2d");
  ink.fillStyle = "#ffffff"; ink.fillRect(0, 0, 1280, 800);
  ink.fillStyle = "#0b57d0"; ink.fillRect(0, 0, 1280, 90);
  ink.fillStyle = "#111111"; ink.font = "44px sans-serif"; ink.fillText("Example Travel", 60, 180);
  return canvas.toDataURL("image/jpeg").split(",")[1];
};
let savedLogins = [];
views.logins = [];
Object.assign(commands, {
  computer: ({ bot, picture }) => {
    const page = mockPages[bot];
    return { browser: window.mockNoBrowser ? "" : "Google Chrome", open: Boolean(page), control: page?.control ?? false, url: page?.url ?? "", title: page?.title ?? "", picture: page?.url && picture ? PICTURE() : "", width: 1280, height: 800, steps: page?.steps ?? null, steps_full: page?.full ?? false };
  },
  control_computer: ({ bot, on }) => { if (on) mockPages[bot] ??= { url: "", title: "" }; if (mockPages[bot]) mockPages[bot].control = on; },
  start_lesson: ({ bot }) => { mockPages[bot] = { url: "", title: "", ...mockPages[bot], control: true, steps: [] }; },
  end_lesson: ({ bot }) => {
    const { steps } = mockPages[bot];
    Object.assign(mockPages[bot], { control: false, steps: null });
    return steps.join("\n");
  },
  write_lesson: async () => { if (window.mockNoWriter) throw "The agent is signed out"; await window.mockWriter; return "Look at the open orders, and tell me which ones are late."; },
  steer_computer: ({ bot, step }) => {
    if (!mockPages[bot]?.control) throw "Take the control first";
    if (step.kind === "go") mockPages[bot].steps?.push(`Open ${step.url}`);
    if (step.kind === "click") mockPages[bot].steps?.push('Click the button "Open orders"');
    if (step.kind === "go") Object.assign(mockPages[bot], { url: step.url, title: "Another page" });
  },
  reset_browser: ({ bot }) => { delete mockPages[bot]; },
  list_logins: () => savedLogins,
  forget_login: ({ site }) => { savedLogins = savedLogins.filter((other) => other !== site); },
  answer_login: ({ id, ...answer }) => {
    const login = views.logins.find((item) => item.id === id);
    if (!answer.refuse && !answer.by_hand && !answer.use_saved && login.password && !answer.password) throw "Fill in the boxes first";
    if (answer.save) savedLogins = [...savedLogins, login.site];
    views.logins = views.logins.filter((item) => item !== login);
    mockEmit("changed");
  },
});
window.mockBrowse = (bot, change) => { mockPages[bot] = { url: "https://travel.example/flights", title: "Flights to Oslo", control: false, ...change }; };
window.mockLogin = (change) => {
  views.logins.push({ id: "login-1", chat: "NOVA", bot: "NOVA", site: "https://travel.example", page: "/account/sign-in", title: "Sign in to Example Travel", button: "Sign in", sends_to: "", reason: "I need your trips to find the booking number.", user: true, password: true, code: false, saved: false, expires: now() + 540, ...change });
  mockEmit("changed");
};
window.mockLoginGone = () => { views.logins = []; mockEmit("changed"); };
