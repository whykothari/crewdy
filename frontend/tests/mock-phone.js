// The commands for the messages from the phone. mock.js comes first.
const mockLink = { name: "", person: "", code: "", problem: "", notices: false };
window.mockPhone = (change) => { Object.assign(mockLink, change); mockEmit("changed"); };
Object.assign(commands, {
  phone: () => ({ ...mockLink }),
  connect_phone: ({ key }) => {
    if (!/^\d+:[\w-]{30,}$/.test(key)) throw "This is not a key of a Telegram bot. It looks like 123456:ABC-DEF…";
    Object.assign(mockLink, { name: "nova_home_bot", person: "", code: "K7QM-92XD" });
  },
  new_phone_code: () => { Object.assign(mockLink, { person: "", code: "P3RT-6WZA", problem: "" }); },
  set_phone_notices: ({ on }) => { mockLink.notices = on; },
  remove_phone: () => { Object.assign(mockLink, { name: "", person: "", code: "", problem: "", notices: false }); },
});
