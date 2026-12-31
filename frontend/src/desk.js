// Crewdy outside its main window: the quick chat, a picture of the screen in a prompt, and the settings for both. The shared
// helpers are in app.js, which loads last. So only the functions here use app.js.

// The quick chat is this same page in a small window, with one chat and no side panels.
const QUICK = new URLSearchParams(location.search).has("quick");
// The keys of the main window that make sense with one chat.
const QUICK_COMMANDS = ["palette", "copy-reply", "toggle-listening", "prev-bot", "next-bot", "zoom-in", "zoom-out", "zoom-reset"];

const DESK_PANES = { Desktop: { body: () => deskSection(), load: () => loadDesk() } };

const QUICK_KEY_CHOICES = [["ctrl+option+space", "⌃⌥Space"], ["option+space", "⌥Space"], ["cmd+shift+space", "⇧⌘Space"], ["", "Off"]];
const HOLD_KEY_CHOICES = [["", "Off"], ["fn", "Fn (globe)"], ["right_option", "Right Option"]];
const PICK_KEYS = { "ctrl+option+space": "⌃⌥⇧Space", "option+space": "⌥⇧Space" };

const desk = { here: null, canType: false };

async function loadDesk() {
  try { [desk.here, desk.canType] = [(await invoke("about")).desk, await invoke("can_type")]; } catch (error) { return settingsStatus(String(error), "no"); }
  if (settingsShows("Desktop")) renderSettings();
}

function deskSection() {
  if (desk.here === null) return [];
  if (!desk.here) {
    return [setting("Quick chat", element("code", {}, "crewdy quick"), "A small window for one chat. In your system settings, add a keyboard shortcut that runs this command.")];
  }
  const values = settingsSheet.values;
  const pick = PICK_KEYS[values.quick_keys];
  return [
    toggle("Show your bots at the notch", "island", "While a bot works or needs you, it shows at the top of the screen. Move the mouse there to see all of them."),
    setting("Quick chat", popup("Quick chat", QUICK_KEY_CHOICES, values.quick_keys, (value) => saveSettings({ quick_keys: value })),
      ["Opens a small chat from any app. ", ...(pick ? [...keycaps(pick), " takes a picture of a part of the screen first, so you can ask about it. "] : []), "A click on the menu bar icon opens it too."]),
    setting("Hold a key to type by voice", popup("Hold a key to type by voice", HOLD_KEY_CHOICES, values.hold_key, (value) => holdKey(value)),
      "Hold it, speak, and let go. Crewdy types your words in the app in front. Your voice stays on this computer, and Crewdy keeps no copy."),
    values.hold_key ? setting("Permission to type", desk.canType ? element("span", { className: "muted" }, "Allowed") : action("Allow…", askToType),
      desk.canType ? "" : "macOS asks you to turn on Crewdy in Privacy & Security, Accessibility. Until then, Crewdy copies your words and you paste them.") : "",
    values.hold_key === "fn" ? element("p", { className: "setting muted" }, "If Fn also opens the emoji window, set “Press 🌐 key to” to “Do Nothing” in System Settings, Keyboard.") : "",
  ];
}

async function holdKey(value) {
  await saveSettings({ hold_key: value });
  if (value && !desk.canType) await askToType();
}

// The person answers in System Settings, so the page looks again when they come back.
async function askToType() {
  await invoke("ask_to_type").catch((error) => settingsStatus(String(error), "no"));
}

function attachPicture({ name, data }) {
  const bytes = Uint8Array.from(atob(data), (char) => char.charCodeAt(0));
  return attachFiles([new File([bytes], name, { type: "image/png" })]);
}

async function pickScreen() {
  try {
    const picture = await invoke("pick_screen");
    if (picture) await attachPicture(picture);
  } catch (error) {
    toast(String(error));
  }
}

// A picture that the person took with the keys, before the quick chat opened.
async function takePicture() {
  if (!QUICK || !view.picture || !currentChat()) return;
  view.picture = false;
  const picture = await invoke("take_picture");
  if (picture) await attachPicture(picture);
}

const chooseChat = () => openPalette({
  placeholder: "Talk to",
  entries: () => [...view.bots.filter((bot) => !bot.hidden), ...view.chats.filter((chat) => !chat.archived)].map((item) => ({
    label: item.name, hint: item.needs ? needsText(item) : item.harness_name ?? KIND_NAMES[item.kind], lead: face(item, "small"), run: () => openPage(item.id) })),
});

const openInCrewdy = () => invoke("show_app", { page: view.page || null }).catch((error) => toast(String(error)));

function startQuick() {
  document.body.classList.add("quick");
  const title = document.getElementById("title");
  title.parentElement.setAttribute("data-tauri-drag-region", "");
  title.title = "Choose a bot or a chat";
  title.setAttribute("aria-haspopup", "dialog");
  document.getElementById("open-in-crewdy").hidden = false;
  document.getElementById("open-in-crewdy").addEventListener("click", openInCrewdy);
  document.addEventListener("keydown", (event) => {
    // A sheet, a menu, or the list of names closes first.
    const open = document.querySelector("dialog[open], .popover:not([hidden])");
    if (event.key === "Escape" && !open && !event.defaultPrevented) invoke("hide_quick").catch(() => {});
  }, true);
  window.addEventListener("focus", () => { if (!document.querySelector("dialog[open]")) promptBox().focus(); });
}

if (QUICK) startQuick();
window.addEventListener("focus", () => { if (settingsShows("Desktop")) loadDesk(); });
