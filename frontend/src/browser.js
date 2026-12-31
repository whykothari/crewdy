// The browser of a bot: its live picture in the details, the sheet where the person uses it, and the box for a sign-in.
// The shared helpers are in app.js, which loads last. So only the functions here use app.js.

const BROWSER_TOOLS = {
  browser_open: (input) => ["Open a page", input.url],
  browser_read: () => ["Read the page"],
  browser_act: (input) => [BROWSER_ACTS[input.action] ?? "Use the page", ["type", "select", "press"].includes(input.action) ? input.text : ""],
  request_login: (input) => ["Ask you to sign in", input.reason],
};
const BROWSER_ACTS = { click: "Click on the page", type: "Type on the page", select: "Pick from a list", press: "Press a key", scroll: "Scroll the page", back: "Go back a page" };
const LOOK_MS = 1000;
const STEER_MS = 400;

const siteName = (site) => site.replace(/^https?:\/\//, "");
const pictureUrl = (now) => (now.picture ? `data:image/jpeg;base64,${now.picture}` : "");

// What the details show of the browser of the open bot.
const computer = { bot: "", now: null, asking: false, used: false };

const computerBox = () => document.querySelector('#profile [data-group="computer"]');
// The classes that hide the details. A question about the layout, such as offsetParent, would draw the page each second.
const HIDES_DETAILS = ["no-details", "details-auto", "no-bot"];

// Asks the core only while the person can see it. The picture costs the most, so a closed group does not ask for one.
async function lookAtComputer() {
  const box = computerBox();
  const hidden = document.hidden || HIDES_DETAILS.some((name) => document.body.classList.contains(name));
  if (computer.asking || !box || hidden || steering.dialog?.open) return;
  const { bot } = computer;
  computer.asking = true;
  let now = null;
  try { now = await invoke("computer", { bot, picture: box.open }); } catch { /* The next look can work. */ }
  computer.asking = false;
  if (now && bot === computer.bot) showComputer(now);
}
setInterval(lookAtComputer, LOOK_MS);

function showComputer(now) {
  const words = ({ picture, ...rest }) => JSON.stringify([Boolean(picture), rest]);
  const same = computer.now && words(computer.now) === words(now);
  computer.now = now;
  // The group opens with the browser, and does not close again under the hand of the person.
  computer.used ||= now.open;
  const box = computerBox();
  const bot = botOf(computer.bot);
  if (!box || !bot) return;
  if (same) {
    const picture = box.querySelector(".computer-picture");
    if (picture) picture.src = pictureUrl(now);
    return;
  }
  keepFocus(box.parentElement, () => box.replaceWith(computerGroup(bot)));
}

function computerGroup(assistant) {
  if (computer.bot !== assistant.id) {
    Object.assign(computer, { bot: assistant.id, now: null, used: false });
    setTimeout(lookAtComputer);
  }
  const { now } = computer;
  const label = !now ? "…" : !now.browser ? "No browser" : now.control ? "You have the control" : now.open ? "Open" : "Closed";
  const box = group("computer", "Computer", !computer.used, label, ...(now ? computerParts(assistant, now) : []));
  box.addEventListener("toggle", () => { if (box.open) { loadLogins(); lookAtComputer(); } });
  return box;
}

const loadLogins = () => loadList("list_logins", "", {});

function computerParts(assistant, now) {
  const { name } = assistant;
  if (!now.browser) return [element("p", { className: "muted note" }, `${name} can use web pages when one of these is on this computer: Google Chrome, Chromium, Microsoft Edge, or Brave.`)];
  const button = (label, tone, run) => {
    const node = element("button", { type: "button", className: `push ${tone}`, dataset: { key: `computer-${label}` } }, label);
    node.addEventListener("click", run);
    return node;
  };
  const shows = now.open && now.url;
  const card = element("div", { className: "card computer" },
    ...(shows ? [
      element("img", { className: "computer-picture", src: pictureUrl(now), alt: `The page that ${name} sees`, hidden: !now.picture }),
      element("p", { className: "computer-title" }, now.title || siteName(now.url)),
      element("p", { className: "muted one-line", title: now.url }, now.url)]
      : [element("p", { className: "muted" }, `${name} has a ${now.browser} of its own, apart from yours. No page is open.`)]),
    element("div", { className: "buttons" },
      button("Reset…", "", () => resetBrowser(assistant)),
      now.control ? "" : button("Teach…", "", () => takeControl(assistant, { teaching: true })),
      button(now.control ? "Open again" : shows ? "Take control" : "Open its browser", "", () => takeControl(assistant)),
      now.control ? button("Give back", "default", () => giveBack(assistant.id)) : ""));
  const sites = listOf("list_logins", "") ?? [];
  return [card, ...(sites.length ? [
    element("p", { className: "section" }, "Saved sign-ins of all bots"),
    element("div", { className: "card saved-logins" }, ...sites.map((site) => element("div", { className: "row", dataset: { key: `login-${site}` } },
      element("span", { className: "one-line", title: site }, siteName(site)), linkButton("Remove…", () => forgetLogin(site), `Remove the saved sign-in for ${siteName(site)}`))))] : [])];
}

async function forgetLogin(site) {
  if (!await confirmSheet(`Remove the sign-in for ${siteName(site)}?`, "Crewdy forgets the name and the password. A bot that needs them asks you again.", "Remove")) return;
  if (await runCommand("forget_login", { site })) await loadLogins();
}

async function resetBrowser({ id, name }) {
  if (!await confirmSheet(`Reset the browser of ${name}?`, `Crewdy closes it and deletes its cookies, its history, and the accounts it is signed in to. The files of ${name} stay. You cannot undo this.`, "Reset")) return;
  if (await runCommand("reset_browser", { bot: id })) toast(`The browser of ${name} is new again`);
  lookAtComputer();
}

// The sheet where the person uses the browser. login is the sign-in that the person does by hand here. While teaching is on,
// Crewdy writes down the steps.
const steering = { dialog: null, bot: "", login: "", teaching: false, ended: false, queue: Promise.resolve(), busy: 0, wheel: null };

function steeringSheet() {
  if (steering.dialog) return steering.dialog;
  const back = element("button", { type: "button", id: "computer-back", className: "close", ariaLabel: "Back a page", title: "Back a page" }, icon("back"));
  const address = element("input", { type: "text", id: "computer-address", ariaLabel: "Page address", autocomplete: "off", spellcheck: false, maxLength: 2000 });
  const form = element("form", { className: "computer-bar" }, back, address, element("button", { type: "submit", className: "push" }, "Go"));
  const picture = element("img", { alt: "" });
  // A picture has no parts for a screen reader, so the address and the title above it say what is open.
  const page = element("div", { id: "computer-page", className: "computer-page", tabIndex: 0, role: "application", ariaLabel: "The page. What you type goes to it. Shift and Escape leaves it." }, picture);
  const done = element("button", { type: "button", id: "computer-done", className: "push default" }, "Give back");
  const cancel = element("button", { type: "button", id: "computer-cancel", className: "push" }, "Cancel");
  const dialog = element("dialog", { id: "computer", className: "sheet computer-sheet" },
    element("h2", { id: "computer-name" }), form, page,
    element("p", { className: "muted", id: "computer-note" }), element("p", { id: "computer-steps", className: "one-line", role: "status" }), element("div", { className: "buttons" }, cancel, done));
  dialog.setAttribute("aria-labelledby", "computer-name");
  Object.assign(steering, { dialog, address, picture, page });
  document.body.append(dialog);

  back.addEventListener("click", () => steer({ kind: "back" }));
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const text = address.value.trim();
    if (!text) return;
    page.focus();
    steer({ kind: "go", url: /^[a-z][a-z0-9+.-]*:\/\//i.test(text) ? text : `https://${text}` });
  });
  const at = (event) => {
    const box = picture.getBoundingClientRect();
    return { x: ((event.clientX - box.left) / box.width) * picture.naturalWidth, y: ((event.clientY - box.top) / box.height) * picture.naturalHeight };
  };
  picture.draggable = false;
  picture.addEventListener("click", (event) => steer({ kind: "click", ...at(event), count: event.detail || 1 }));
  page.addEventListener("wheel", (event) => {
    event.preventDefault();
    // A wheel sends many events, so the ones that wait become one step.
    if (steering.wheel) { steering.wheel.dx += event.deltaX; steering.wheel.dy += event.deltaY; return; }
    steering.wheel = { kind: "scroll", ...at(event), dx: event.deltaX, dy: event.deltaY };
    steer(() => { const step = steering.wheel; steering.wheel = null; return step; });
  }, { passive: false });
  page.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && event.shiftKey) { event.preventDefault(); return done.focus(); }
    // The shortcuts of the computer stay with the computer. Paste has its own event.
    if (event.metaKey || event.ctrlKey || event.isComposing || ["Shift", "Alt", "CapsLock", "Dead"].includes(event.key)) return;
    event.preventDefault();
    event.stopPropagation();
    const text = event.key === "Enter" ? "\r" : event.key.length === 1 ? event.key : "";
    steer({ kind: "key", key: event.key, code: event.code, number: event.keyCode, text, held: event.shiftKey ? 8 : 0 });
  });
  page.addEventListener("paste", (event) => {
    event.preventDefault();
    const text = event.clipboardData.getData("text/plain");
    if (text) steer({ kind: "text", text });
  });
  cancel.addEventListener("click", async () => {
    // The person did these steps by hand, so a wrong click must not lose them.
    if (document.getElementById("computer-steps").textContent && !await confirmSheet("Throw away these steps?", "Crewdy does not save what you showed. You cannot undo this.", "Throw away")) return;
    if (dialog.open) endLesson(false);
  });
  done.addEventListener("click", () => (isTeaching() ? endLesson() : dialog.close()));
  dialog.addEventListener("cancel", (event) => { if (isTeaching()) { event.preventDefault(); endLesson(); } });
  // Each way out of the sheet gives the control back, so no bot waits for a sheet that is gone.
  dialog.addEventListener("close", async () => {
    picture.removeAttribute("src");
    const { bot, login, given } = steering;
    steering.login = "";
    if (!given) await giveBack(bot);
    if (login && await confirmSheet("Did you sign in?", `${nameOf(bot)} goes on when you say yes.`, "Yes", "default")) await runCommand("answer_login", { id: login, by_hand: true });
  });
  return dialog;
}

// The steps go one after the other, so the letters stay in order.
function steer(step) {
  const { bot } = steering;
  if (steering.ended) return;
  steering.busy += 1;
  steering.queue = steering.queue.then(() => invoke("steer_computer", { bot, step: typeof step === "function" ? step() : step }))
    .catch((error) => toast(String(error)))
    .finally(() => { steering.busy -= 1; if (!steering.busy) drawSteering(); });
}

async function drawSteering() {
  if (!steering.dialog.open || steering.ended) return;
  const { bot } = steering;
  let now = null;
  try { now = await invoke("computer", { bot, picture: true }); } catch { /* The next look can work. */ }
  if (!now || !steering.dialog.open || bot !== steering.bot) return;
  // The sheet stays, because the next key of the person would else go to the chat behind it.
  if (!now.control) {
    // The steps that the person showed so far are still there.
    if (now.steps && steering.teaching) return endLesson();
    steering.ended = true;
    document.getElementById("computer-note").textContent = "Your control ended, because this browser closed or was given back.";
    document.getElementById("computer-done").textContent = "Close";
    document.getElementById("computer-cancel").hidden = true;
    return;
  }
  if (document.activeElement !== steering.address) steering.address.value = now.url;
  if (now.picture) steering.picture.src = pictureUrl(now);
  if (now.steps) showSteps(now.steps, now.steps_full);
}

const isTeaching = () => steering.teaching && !steering.ended;

function showSteps(steps, full = false) {
  const line = document.getElementById("computer-steps");
  const text = full ? "A routine has no room for more steps. Click Done to keep these." : steps.length ? `Step ${steps.length}: ${steps.at(-1)}` : "";
  if (line.textContent !== text) Object.assign(line, { textContent: text, title: text });
}

// The steps of the lesson go to the sheet of a new routine, where the person corrects them.
async function endLesson(keep = true) {
  const { dialog, bot } = steering;
  const done = document.getElementById("computer-done");
  if (done.disabled) return;
  done.disabled = true;
  await steering.queue;
  try {
    const steps = await invoke("end_lesson", { bot });
    steering.given = true;
    dialog.close();
    lookAtComputer();
    if (!keep) return;
    if (steps) openTaught(bot, steps); else toast("Crewdy saw no step, so there is nothing to save");
  } catch (error) {
    toast(String(error));
  } finally {
    done.disabled = false;
  }
}

async function openTaught(bot, steps) {
  const name = nameOf(bot);
  const host = steps.match(/https?:\/\/([^/\s?#]+)/)?.[1];
  const routine = { id: 0, bot, name: (host ? `Task on ${host}` : "").slice(0, 60), instruction: "", steps, schedule: FIRST_SCHEDULE.routine, on: true, kind: "routine", url: "", level: "notice", at: "", quiet: true };
  openRoutine(routine);
  const box = routineSheet.instruction;
  const say = (text) => { box.placeholder = text; };
  say(`${name} writes this from your steps. You can also type it.`);
  let text = "";
  try { text = await invoke("write_lesson", { bot, steps }); } catch { /* The person can write it. */ }
  // The person can be in another routine by now, or have typed their own words.
  if (routineSheet.routine !== routine || !routineSheet.dialog.open) return;
  if (!text) return say(`${name} could not write this. Type what it must do with these steps.`);
  if (!box.value.trim()) box.value = text;
}

async function takeControl(assistant, { login = "", teaching = false } = {}) {
  if (!await runCommand(...(teaching ? ["start_lesson", { bot: assistant.id }] : ["control_computer", { bot: assistant.id, on: true }]))) return;
  const dialog = steeringSheet();
  Object.assign(steering, { bot: assistant.id, login, teaching, ended: false, given: false });
  showSteps([]);
  document.getElementById("computer-done").textContent = teaching ? "Done" : "Give back";
  document.getElementById("computer-cancel").hidden = !teaching;
  document.getElementById("computer-name").textContent = teaching ? `Teach ${assistant.name} a task` : `The browser of ${assistant.name}`;
  document.getElementById("computer-note").textContent = teaching ? "Do the task once. Crewdy writes down each step and leaves out the passwords, codes, and card numbers it finds. You check the steps at the end."
    : `${assistant.name} waits while you have the control. It can read the page that you leave open.`;
  steering.address.value = "";
  dialog.showModal();
  await drawSteering();
  (steering.address.value ? steering.page : steering.address).focus();
  const look = setInterval(() => {
    if (!dialog.open) return clearInterval(look);
    if (!steering.busy && !document.hidden) drawSteering();
  }, STEER_MS);
}

async function giveBack(bot) {
  await runCommand("control_computer", { bot, on: false });
  lookAtComputer();
}

// The sign-ins that wait, for the bar above the chat.
const loginAsks = () => (view.logins ?? []).map(({ chat, bot, site, expires }) => ({ chat, bot, title: `Sign in to ${siteName(site)}`, created: expires }));

const loginSheet = { dialog: null, id: "", sending: false };

// The first sign-in that waits in the open chat, above the prompt box. The sheet opens only on a click, so it never takes
// what the person types at that moment.
function renderLogins() {
  if (loginSheet.dialog?.open && !loginSheet.sending && !view.logins.some((login) => login.id === loginSheet.id)) endLogin();
  let bar = document.getElementById("logins");
  const login = (view.logins ?? []).find((item) => item.chat === view.page);
  if (!bar && !login) return;
  if (!bar) {
    bar = element("div", { id: "logins", className: "retry-bar login-bar", role: "group", ariaLabel: "Sign-in" });
    document.getElementById("composer").before(bar);
  }
  if (bar.dataset.login === (login?.id ?? "")) return;
  bar.dataset.login = login?.id ?? "";
  bar.hidden = !login;
  if (!login) return bar.replaceChildren();
  const expires = element("p", { className: "muted expires", dataset: { until: String(login.expires) } });
  tickExpiry(expires);
  const refuse = element("button", { type: "button", className: "push" }, "Refuse");
  refuse.addEventListener("click", () => runCommand("answer_login", { id: login.id, refuse: true }));
  const open = element("button", { type: "button", className: "push default" }, "Sign in…");
  open.addEventListener("click", () => openLogin(login));
  bar.replaceChildren(icon("alert"), element("div", { className: "text" }, element("p", {}, `${nameOf(login.bot)} asks you to sign in to ${siteName(login.site)}`), expires), refuse, open);
}

// The sheet stays until the person closes it, because the next key would else go to the chat behind it.
function endLogin() {
  const { dialog } = loginSheet;
  if (dialog.dataset.ended) return;
  dialog.dataset.ended = "true";
  dialog.focus();
  for (const node of dialog.querySelectorAll("input")) Object.assign(node, { value: "", disabled: true });
  const close = element("button", { type: "button", className: "push" }, "Close");
  close.addEventListener("click", () => dialog.close());
  dialog.querySelector(".buttons").replaceChildren(close);
  dialog.querySelector(".push.wide")?.remove();
  Object.assign(dialog.querySelector(".field-error"), { textContent: "This sign-in ended. Ask the bot again if you still need it.", hidden: false });
}

function openLogin(login) {
  loginSheet.dialog ??= document.body.appendChild(element("dialog", { id: "login", className: "sheet login-sheet", tabIndex: -1 }));
  const { dialog } = loginSheet;
  const { id, site } = login;
  const name = nameOf(login.bot);
  loginSheet.id = id;
  delete dialog.dataset.ended;
  const field = (label, type) => {
    const input = element("input", { type, autocomplete: "off", spellcheck: false, autocapitalize: "off", maxLength: 500 });
    return { input, node: element("label", { className: "field" }, element("span", {}, label), input) };
  };
  const user = login.user && field("User name or email", "text");
  const password = login.password && field("Password", "password");
  const code = login.code && field("Code", "text");
  if (code) Object.assign(code.input, { inputMode: "numeric" });
  const fields = [user, password, code].filter(Boolean);
  const save = element("input", { type: "checkbox" });
  const error = element("p", { className: "field-error", role: "alert", hidden: true });
  const button = (label, tone, run, type = "button") => {
    const node = element("button", { type, className: `push ${tone}` }, label);
    if (run) node.addEventListener("click", run);
    return node;
  };
  const send = async (values) => {
    for (const node of dialog.querySelectorAll("button, input")) node.disabled = true;
    loginSheet.sending = true;
    try {
      await invoke("answer_login", { id, ...values });
      if (loginSheet.id === id) dialog.close();
      await refresh();
      if (values.save) await loadLogins();
    } catch (problem) {
      for (const node of dialog.querySelectorAll("button, input")) node.disabled = false;
      Object.assign(error, { textContent: String(problem), hidden: false });
      (fields.find(({ input }) => !input.value) ?? fields[0]).input.focus();
    } finally {
      loginSheet.sending = false;
    }
  };
  const form = element("form", { noValidate: true },
    element("h2", { id: "login-title" }, `Sign in to ${siteName(site)}`),
    element("p", { className: "login-site" }, site),
    // The words of the page say what the sign-in is for. A site can ask for the password again before it does something big.
    element("dl", { className: "login-page" }, ...[["Page", [login.title, login.page].filter(Boolean).join(", ")], ["Button", login.button], ["Sends to", login.sends_to]]
      .filter(([, text]) => text).flatMap(([label, text]) => [element("dt", {}, label), element("dd", {}, text)])),
    ...(login.reason ? [element("p", { className: "muted" }, `${name} says: “${login.reason}”`)] : []),
    ...(login.saved ? [button("Use the saved sign-in", "default wide", () => send({ use_saved: true })), element("p", { className: "muted login-or" }, "Or type another one")] : []),
    ...fields.map(({ node }) => node),
    // A code works once, so there is nothing to keep.
    code ? "" : element("label", { className: "login-save" }, save, `Keep it in the ${MAC ? "Keychain" : "password store"} for this site`),
    error,
    element("p", { className: "muted login-note" }, `Crewdy types it on the page, and ${name} never sees it.`),
    element("div", { className: "buttons" },
      button("Do it in the browser", "login-hand", () => { dialog.close(); takeControl(botOf(login.bot), { login: id }); }),
      button("Refuse", "", () => send({ refuse: true })),
      button("Sign in", login.saved ? "" : "default", null, "submit")));
  form.addEventListener("input", () => { error.hidden = true; });
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    send({ user: user ? user.input.value : "", password: password ? password.input.value : "", code: code ? code.input.value.trim() : "", save: save.checked });
  });
  dialog.setAttribute("aria-labelledby", "login-title");
  dialog.replaceChildren(form);
  // Nothing that the person typed stays in the window.
  dialog.addEventListener("close", () => dialog.replaceChildren(), { once: true });
  dialog.showModal();
  if (!login.saved) fields[0].input.focus();
}
