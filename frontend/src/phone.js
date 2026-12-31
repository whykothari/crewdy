// Messages from the person's phone, through their own Telegram bot. The shared helpers are in app.js, which loads last. So only
// the functions here use app.js.

const PHONE_PANES = { Phone: { body: () => phoneSection(), load: () => loadPhone() } };
const phone = { link: null, key: "" };
const isFromPhone = (turn) => turn?.origin === "phone";

async function loadPhone() {
  try { phone.link = await invoke("phone"); } catch (error) { return settingsStatus(String(error), "no"); }
  if (settingsShows("Phone")) renderSettings();
}

async function changePhone(command, args = {}) {
  settingsStatus("");
  try { await invoke(command, args); } catch (error) { settingsStatus(String(error), "no"); }
  await loadPhone();
}

function phoneSection() {
  const { link } = phone;
  if (!link) return [];
  const plain = "Telegram can read these messages, so do not send a password or a private number. Only your account can write to your bots, and a step that needs your approval waits in Crewdy. Anyone who has your phone can also ask your bots what they know.";
  return [...(link.name ? phoneParts(link) : keyParts()), element("p", { className: "setting muted" }, plain)];
}

function keyParts() {
  const input = element("input", { type: "password", autocomplete: "off", spellcheck: false, value: phone.key, placeholder: "123456:ABC-DEF…", ariaLabel: "Key of your Telegram bot", dataset: { key: "phone-key" } });
  input.addEventListener("input", () => { phone.key = input.value; });
  const connect = action("Connect", async () => {
    connect.disabled = true;
    await changePhone("connect_phone", { key: phone.key });
    if (phone.link?.name) phone.key = "";
    if (settingsShows("Phone")) renderSettings();
  }, "default");
  input.addEventListener("keydown", (event) => { if (event.key === "Enter") { event.preventDefault(); connect.click(); } });
  return [
    element("div", { className: "setting phone-start" }, element("span", { className: "text" }, element("p", {}, "Write to your bots from your phone"),
      element("ol", { className: "phone-steps muted" },
        element("li", {}, "In Telegram, open @BotFather and send ", element("code", {}, "/newbot"), ". Give it a name."),
        element("li", {}, "Copy the key that it sends you, and paste it here. Telegram calls it a token."),
        element("li", {}, "Send the code of Crewdy to your new bot.")))),
    element("div", { className: "setting phone-key" }, input, connect)];
}

function phoneParts({ name, person, code, problem, notices }) {
  const again = () => changePhone("new_phone_code");
  const remove = action("Remove…", async () => {
    if (await confirmSheet("Remove the phone?", "Your phone cannot write to your bots any more. The messages stay in Telegram and in the chats.", "Remove")) await changePhone("remove_phone");
  }, "danger-text");
  const notice = element("input", { type: "checkbox", role: "switch", className: "switch", checked: notices, dataset: { key: "phone-notices" } });
  notice.addEventListener("change", () => changePhone("set_phone_notices", { on: notice.checked }));
  const copy = action("Copy the link", () => copyText(`https://t.me/${name}?start=${code}`).then((copied) => copied && settingsStatus("Link copied. Open it on your phone.", "ok")));
  return [
    setting(`@${name}`, remove, person ? `${person} can write to your bots.` : "No phone is linked yet."),
    person ? "" : code
      ? element("div", { className: "setting" }, element("span", { className: "text" }, element("p", {}, `Send this code to @${name} in Telegram`), element("p", { className: "phone-code" }, code),
        element("p", { className: "muted" }, "It works one time, for 10 minutes.")), copy)
      : setting("Link your phone", action("New code", again, "default"), "The code links one Telegram account."),
    problem ? element("div", { className: "setting", role: "alert" }, element("p", { className: "problem" }, icon("alert"), element("span", {}, problem))) : "",
    person ? element("label", { className: "setting" }, element("span", { className: "text" }, element("p", {}, "Send me notices too"),
      element("p", { className: "muted" }, "Reminders, news from your bots, and steps that wait for your approval. Answers to your messages always come.")), notice) : "",
    person ? setting("How it works", "", "Your bots answer while this computer is awake and Crewdy is open. Start with a name to choose the bot, as in “Nova, what is on today?”. Send /bots to see your bots, or /stop to stop the work.") : "",
    person ? setting("Another account", action("Link again", again), "The account from before cannot write any more.") : ""];
}
