// The commands for the quick chat, the island, and the picture of the screen. mock.js comes first.
Object.assign(mockSettings, { island: true, quick_keys: "ctrl+option+space", hold_key: "" });
Object.assign(views, { typing: false, picture: false, speaking: null, answering: null });
// One white dot as PNG.
const mockPicture = { name: "Screen.png", data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII=" };
window.mockDesk = { here: true, canType: false };
const mockAbout = commands.about;
Object.assign(commands, {
  about: () => ({ ...mockAbout(), desk: mockDesk.here }),
  can_type: () => mockDesk.canType,
  ask_to_type: () => {},
  pick_screen: () => mockPicture,
  take_picture: () => { const taken = views.picture ? mockPicture : null; views.picture = false; return taken; },
  show_app: ({ page }) => { if (page) views.page = page; },
  hide_quick: () => {},
  island_shape: () => {},
});
