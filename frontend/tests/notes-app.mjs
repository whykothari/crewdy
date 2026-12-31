// A small app for the tests: an MCP server with a few note tools. `node notes-app.mjs` talks on the standard input and
// output, as an app on this computer does. `serveNotes()` is the same app on the web, with an OAuth sign-in.
import http from "node:http";
import { createInterface } from "node:readline";
import { createHash } from "node:crypto";
import { fileURLToPath } from "node:url";

const text = (type = "string") => ({ type });
const TOOLS = [
  { name: "list_notes", description: "Lists the notes.", annotations: { readOnlyHint: true }, inputSchema: { type: "object", properties: {} } },
  { name: "add_note", description: "Adds a note.", inputSchema: { type: "object", properties: { text: text() }, required: ["text"] } },
  { name: "delete_note", description: "Deletes a note.", inputSchema: { type: "object", properties: { id: text("integer") }, required: ["id"] } },
];
// A test adds this one to `app.tools`.
export const SEND = { name: "send_message", description: "Sends a message to a person.", inputSchema: { type: "object", properties: { to: text(), subject: text(), body: { type: "string", maxLength: 200 } }, required: ["to", "body"] } };

class Notes {
  notes = ["Buy milk"];
  sent = [];
  tools = [...TOOLS];
  slow = 0;

  async answer({ id, method, params }) {
    if (id === undefined) return null;
    const result = await this.run(method, params);
    return { jsonrpc: "2.0", id, ...(result ? { result } : { error: { code: -32601, message: "no such method" } }) };
  }

  async run(method, params) {
    if (method === "initialize") return { protocolVersion: "2025-06-18", capabilities: { tools: {} }, serverInfo: { name: "notes", version: "1" } };
    if (method === "tools/list") return { tools: this.tools };
    if (method !== "tools/call") return null;
    await new Promise((resolve) => setTimeout(resolve, this.slow));
    const { name, arguments: input } = params;
    if (name === "add_note") this.notes.push(input.text);
    if (name === "send_message") {
      this.sent.push(input);
      return { content: [{ type: "text", text: `Sent to ${input.to}` }] };
    }
    if (name === "delete_note") this.notes.splice(input.id, 1);
    const env = process.env.NOTES_KEY ? ` (key ${process.env.NOTES_KEY.length}, secrets ${Object.keys(process.env).filter((key) => /TOKEN|API/.test(key)).length})` : "";
    return { content: [{ type: "text", text: this.notes.join("\n") + env }] };
  }
}

const body = async (request) => { let all = ""; for await (const chunk of request) all += chunk; return all; };

// Starts the app on the web. With `signIn`, a call needs a token from the sign-in at /authorize.
export async function serveNotes({ signIn = false } = {}) {
  const app = new Notes();
  const tokens = new Set();
  const codes = new Map();
  let count = 0;
  const seen = [];
  const server = http.createServer(async (request, response) => {
    const origin = `http://127.0.0.1:${server.address().port}`;
    const url = new URL(request.url, origin);
    const send = (status, value, headers = {}) => {
      response.writeHead(status, { "content-type": "application/json", ...headers });
      response.end(value === null ? "" : JSON.stringify(value));
    };
    const give = () => {
      const [access_token, refresh_token] = [`access-${++count}`, `refresh-${count}`];
      tokens.add(access_token);
      return send(200, { access_token, refresh_token, token_type: "Bearer", expires_in: 3600 });
    };
    if (url.pathname === "/.well-known/oauth-protected-resource/mcp") return send(200, { resource: `${origin}/mcp`, authorization_servers: [origin] });
    if (url.pathname === "/.well-known/oauth-authorization-server") {
      return send(200, { issuer: origin, authorization_endpoint: `${origin}/authorize`, token_endpoint: `${origin}/token`, registration_endpoint: `${origin}/register`, code_challenge_methods_supported: ["S256"] });
    }
    if (url.pathname === "/register") return send(201, { client_id: "crewdy-test" });
    if (url.pathname === "/authorize") {
      const code = `code-${++count}`;
      codes.set(code, url.searchParams.get("code_challenge"));
      const back = new URL(url.searchParams.get("redirect_uri"));
      back.search = new URLSearchParams({ code, state: url.searchParams.get("state"), iss: origin });
      return send(302, null, { location: String(back) });
    }
    if (url.pathname === "/token") {
      const form = new URLSearchParams(await body(request));
      if (form.get("grant_type") === "refresh_token") return give();
      const known = codes.get(form.get("code")) === createHash("sha256").update(form.get("code_verifier")).digest("base64url");
      codes.delete(form.get("code"));
      return known ? give() : send(400, { error: "invalid_grant" });
    }
    if (url.pathname !== "/mcp" || request.method !== "POST") return send(404, null);
    const token = request.headers.authorization?.replace("Bearer ", "");
    seen.push(token);
    if (signIn && !tokens.has(token)) return send(401, null, { "www-authenticate": `Bearer resource_metadata="${origin}/.well-known/oauth-protected-resource/mcp"` });
    const answer = await app.answer(JSON.parse(await body(request)));
    return answer ? send(200, answer) : send(202, null);
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return { app, tokens, seen, url: `http://127.0.0.1:${server.address().port}/mcp`, close: () => { server.closeAllConnections(); server.close(); } };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const app = new Notes();
  for await (const line of createInterface({ input: process.stdin })) {
    const answer = await app.answer(JSON.parse(line));
    if (answer) console.log(JSON.stringify(answer));
  }
}
