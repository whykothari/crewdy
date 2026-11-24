// Connects the page to the Crewdy server with one WebSocket. The app window gets the address and the token in
// window.__CREWDY__. A browser gets the token in the address, as in http://127.0.0.1:<port>/#token=<token>.
// Without either, the page uses window.__TAURI__ as it is, which is how the tests with mock.js run.
"use strict";

window.crewdyBridge = (() => {
  const given = window.__CREWDY__;
  let token = given?.token ?? new URLSearchParams(location.hash.slice(1)).get("token");
  if (!given) {
    // Keep the token out of the address bar, the history, and screenshots. The tab keeps it for a reload.
    try {
      if (token) sessionStorage.setItem("crewdy-token", token);
      else token = sessionStorage.getItem("crewdy-token");
    } catch { /* Without storage, a reload needs the address with the token again. */ }
    if (location.hash) history.replaceState(null, "", location.pathname + location.search);
  }
  if (!token) return null;
  const address = given?.socket ?? `ws://${location.host}/ws`;

  const waiting = new Map();
  const handlers = new Map();
  let next = 1;
  let socket = null;
  let ready = null;

  function fire(event, payload) {
    for (const handler of handlers.get(event) ?? []) handler({ event, payload });
  }

  function connect() {
    ready = new Promise((resolve, reject) => {
      socket = new WebSocket(address);
      socket.addEventListener("open", () => socket.send(JSON.stringify({ token })));
      socket.addEventListener("message", ({ data }) => {
        const message = JSON.parse(data);
        if (message.event === "ready") return resolve();
        if (message.event) return fire(message.event, message.payload);
        const call = waiting.get(message.id);
        if (!call) return;
        waiting.delete(message.id);
        if (message.error !== undefined) call.reject(message.error);
        else call.resolve(message.ok ?? null);
      });
      socket.addEventListener("close", () => {
        reject(new Error("Crewdy is not running"));
        // Until the next connection is ready, a command fails at once and does not wait for a reply.
        ready = Promise.reject(new Error("Crewdy is not connected"));
        ready.catch(() => {});
        for (const call of waiting.values()) call.reject("Crewdy stopped. Open it again.");
        waiting.clear();
        // The app can restart its server, so try again after a short wait.
        setTimeout(() => connect().then(() => fire("changed", null)).catch(() => {}), 1000);
      });
    });
    return ready;
  }
  connect().catch(() => {});

  async function invoke(cmd, args = {}) {
    try { await ready; } catch { throw "Crewdy is not connected. Wait a moment, then try again."; }
    if (socket.readyState !== WebSocket.OPEN) throw "Crewdy is not connected. Wait a moment, then try again.";
    const id = next++;
    return new Promise((resolve, reject) => {
      waiting.set(id, { resolve, reject });
      socket.send(JSON.stringify({ id, cmd, args }));
    });
  }

  async function listen(event, handler) {
    if (!handlers.has(event)) handlers.set(event, new Set());
    handlers.get(event).add(handler);
    return () => handlers.get(event).delete(handler);
  }

  return { invoke, listen };
})();
