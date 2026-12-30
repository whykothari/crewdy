// Runs in a world of its own in the page, so the scripts of the page cannot see it or change it. The numbers of the
// elements stay here, so they end with the document.
(command, input) => {
  const LIMIT = 200000;
  const LABEL = 120;
  const NATIVE = "a[href], button, input, select, textarea, summary";
  const ROLES = ["button", "link", "checkbox", "radio", "switch", "tab", "menuitem", "menuitemcheckbox", "menuitemradio", "option", "combobox", "textbox", "searchbox", "slider", "spinbutton"];
  const ACTIVE = `${NATIVE}, [onclick], [contenteditable=""], [contenteditable="true"], ${ROLES.map((role) => `[role="${role}"]`).join(", ")}`;
  const SKIP = ["SCRIPT", "STYLE", "NOSCRIPT", "TEMPLATE", "HEAD", "SVG", "CANVAS", "OBJECT", "EMBED"];
  const PLAIN_INPUTS = ["button", "submit", "reset", "image", "checkbox", "radio", "file", "range", "color"];
  const memory = (globalThis.crewdy ??= { elements: [], guarded: new WeakMap() });
  const clean = (text) => String(text ?? "").replace(/[\p{C}\p{Z}\s]+/gu, " ").trim();
  // A field with the name "method" or "getAttribute" hides that part of its form, so a form is read this way.
  const attr = (node, name) => Element.prototype.getAttribute.call(node, name) ?? "";
  const cut = (text, size = LABEL) => (text.length > size ? `${text.slice(0, size)}…` : text);
  const shown = (node) => node.checkVisibility({ visibilityProperty: true });

  function labelOf(node) {
    const outside = [...(node.labels ?? [])].map((label) => label.innerText).join(" ");
    const named = (node.getAttribute("aria-labelledby") ?? "").split(/\s+/).filter(Boolean).map((id) => node.getRootNode().getElementById?.(id)?.innerText).join(" ");
    const value = node.tagName === "INPUT" && ["button", "submit", "reset"].includes(node.type) ? node.value || node.type : "";
    const inside = ["INPUT", "SELECT", "TEXTAREA"].includes(node.tagName) || node.isContentEditable ? "" : node.innerText;
    const picture = node.querySelector?.("img[alt]")?.alt ?? "";
    return clean([inside, value, outside, named, node.getAttribute("aria-label"), node.getAttribute("placeholder"), node.getAttribute("title"), node.alt, picture]
      .find((text) => clean(text)));
  }

  // What a field holds that no bot may read or write: "password", "code", "card", "private" for the text of the person, or
  // nothing.
  function guard(node) {
    const known = memory.guarded.get(node);
    if (known) return known;
    if (!["INPUT", "TEXTAREA"].includes(node.tagName) || PLAIN_INPUTS.includes(node.type)) return "";
    const hints = (node.getAttribute("autocomplete") ?? "").toLowerCase();
    const words = [node.name, node.id, labelOf(node), node.getAttribute("aria-label"), node.placeholder, node.title].join(" ").replace(/([a-z])([A-Z])/g, "$1 $2").toLowerCase();
    let kind = "";
    if (node.type === "password") kind = /\b(cvc|cvv|csc)/.test(words) || hints.includes("cc-") ? "card" : "password";
    else if (hints.includes("password")) kind = "password";
    else if (hints.includes("one-time-code")) kind = "code";
    else if (hints.includes("cc-")) kind = "card";
    else if (/pass ?-?_?(word|code|phrase|wd)|\bpwd\b|secret|\bpin\b/.test(words)) kind = "password";
    else if (/\b(otp|totp|2fa|mfa)\b|one[ _-]?time|two[ _-]?factor|(verification|security|authentication|login|sms)[ _-]?code/.test(words)) kind = "code";
    else if (/card[ _-]?(number|no\b|num)|cc[ _-]?(number|num|exp)|\b(cvc|cvv|csc|iban)\b|routing[ _-]?number|account[ _-]?number|social security|\bssn\b/.test(words)) kind = "card";
    // "Show password" turns the field into plain text, and it still holds the password.
    if (kind) memory.guarded.set(node, kind);
    return kind;
  }

  const roleOf = (node) => {
    const role = node.getAttribute("role");
    if (role) return clean(role);
    if (node.tagName === "A") return "link";
    if (node.tagName === "SELECT") return "list";
    if (node.tagName === "TEXTAREA" || node.isContentEditable) return "text box";
    if (node.tagName !== "INPUT") return "button";
    return { button: "button", submit: "button", reset: "button", image: "button", checkbox: "checkbox", radio: "radio", file: "file field" }[node.type] ?? "text box";
  };
  const writable = (node) => node.isContentEditable || node.tagName === "TEXTAREA" || (node.tagName === "INPUT" && !PLAIN_INPUTS.includes(node.type));
  const isSearch = (node) => node.type === "search" || node.getAttribute("role") === "searchbox" || Boolean(node.closest("[role=search], search"))
    || ["q", "query", "search", "s"].includes(node.name?.toLowerCase());

  function stateOf(node) {
    const kind = guard(node);
    if (kind) return node.value || kind === "private" ? " (filled, hidden)" : ` (a ${kind} field)`;
    if (["checkbox", "radio"].includes(node.type)) return node.checked ? " (on)" : " (off)";
    if (node.tagName === "SELECT") {
      const options = [...node.options].slice(0, 30).map((option) => cut(clean(option.text), 40));
      return ` = "${cut(clean(node.selectedOptions[0]?.text))}" (choices: ${options.join(", ")})`;
    }
    if (node.tagName === "INPUT" || node.tagName === "TEXTAREA") return PLAIN_INPUTS.includes(node.type) ? "" : ` = "${cut(clean(node.value), 300)}"`;
    if (node.isContentEditable) return ` = "${cut(clean(node.innerText), 300)}"`;
    return ["aria-checked", "aria-selected", "aria-expanded"].filter((name) => node.hasAttribute(name)).map((name) => ` (${name.slice(5)}: ${clean(node.getAttribute(name))})`).join("");
  }

  function read() {
    memory.elements = [];
    const out = [];
    let size = 0;
    const put = (text) => { out.push(text); size += text.length; };
    const inside = (node) => {
      if (node.shadowRoot) return [...node.shadowRoot.childNodes];
      if (node.tagName === "SLOT" && node.assignedNodes().length) return node.assignedNodes();
      return [...node.childNodes];
    };
    const walk = (node) => {
      if (size > LIMIT) return;
      if (node.nodeType === Node.TEXT_NODE) return put(node.data.replace(/\s+/g, " "));
      if (node.nodeType !== Node.ELEMENT_NODE || SKIP.includes(node.tagName.toUpperCase())) return;
      if (!shown(node) && node.tagName !== "SLOT" && getComputedStyle(node).display !== "contents") return;
      if (node.tagName === "IFRAME") {
        // Another site in the page has its own limits, so a bot gets only its name.
        if (node.contentDocument?.body) return walk(node.contentDocument.body);
        return put(`\n(A part of the page from ${clean(node.src).split("/")[2] ?? "another site"}, which only the person can use)\n`);
      }
      if (node.tagName === "IMG") return node.alt && put(` (picture: ${cut(clean(node.alt))}) `);
      if (node.tagName === "BR") return put("\n");
      if (node.matches(ACTIVE)) {
        const number = memory.elements.push(new WeakRef(node));
        const off = node.disabled || node.getAttribute("aria-disabled") === "true" ? " (off)" : "";
        const holds = !node.matches(NATIVE) && !writable(node) && node.querySelector(ACTIVE);
        put(` [${number}] ${roleOf(node)} "${cut(labelOf(node))}"${stateOf(node)}${off} `);
        if (!holds) return;
      }
      const block = !["inline", "inline-block", "contents"].includes(getComputedStyle(node).display);
      if (block) put(/^H[1-6]$/.test(node.tagName) ? `\n${"#".repeat(Number(node.tagName[1]))} ` : node.tagName === "LI" ? "\n- " : "\n");
      for (const child of inside(node)) walk(child);
      if (block) put("\n");
      if (["TD", "TH"].includes(node.tagName)) put(" | ");
    };
    if (document.body) walk(document.body);
    return { text: out.join("").replace(/[ \t]+/g, " ").replace(/ ?\n[ \n]*/g, "\n").trim() };
  }

  // Where a form goes. One with no address, or with a broken one, goes to its own page.
  const target = (to) => { try { return new URL(to || location.href, document.baseURI).href; } catch { return location.href; } };

  function find(number) {
    const node = memory.elements[number - 1]?.deref();
    return node?.isConnected && shown(node) ? node : null;
  }

  // All that decides whether an action needs the person, as it is at this moment.
  function describe(number) {
    const node = find(number);
    if (!node) return null;
    const form = node.form ?? node.closest("form");
    const link = node.closest("a[href]");
    const to = form && (attr(node, "formaction") || attr(form, "action"));
    const option = node.tagName === "SELECT" ? [...node.options].map((item) => clean(item.text)) : [];
    return {
      role: roleOf(node), label: cut(labelOf(node)), guard: guard(node), file: node.type === "file",
      hints: cut([node.getAttribute("aria-label"), node.title, node.name, node.id, node.value && PLAIN_INPUTS.includes(node.type) ? node.value : ""].map(clean).join(" "), 300),
      writable: writable(node), search: writable(node) && isSearch(node), options: option,
      link: link && !link.hasAttribute("download") ? link.href : "",
      form: Boolean(form), post: Boolean(form) && (attr(node, "formmethod") || attr(form, "method")).toLowerCase() === "post", action: form ? target(to) : "",
      off: Boolean(node.disabled) || node.getAttribute("aria-disabled") === "true",
    };
  }

  // The middle of an element in the window, or what covers it. A page can put another button over the one that the person
  // said yes to.
  function point(number) {
    const node = find(number);
    if (!node) return null;
    node.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
    const box = [...node.getClientRects()].find((rect) => rect.width && rect.height) ?? node.getBoundingClientRect();
    let [x, y] = [box.x + box.width / 2, box.y + box.height / 2];
    let hit = node.getRootNode().elementFromPoint(x, y);
    while (hit?.shadowRoot && hit !== node) {
      const deeper = hit.shadowRoot.elementFromPoint(x, y);
      if (!deeper || deeper === hit) break;
      hit = deeper;
    }
    const same = hit && (node.contains(hit) || hit.contains(node) && !hit.matches(ACTIVE) || [...(node.labels ?? [])].some((label) => label.contains(hit)));
    if (!same) return { covered: hit ? cut(clean(hit.innerText)) || hit.tagName.toLowerCase() : "nothing" };
    for (let view = node.ownerDocument.defaultView; view !== globalThis && view?.frameElement; view = view.parent) {
      const frame = view.frameElement.getBoundingClientRect();
      [x, y] = [x + frame.x + view.frameElement.clientLeft, y + frame.y + view.frameElement.clientTop];
    }
    return { x, y };
  }

  function focus(number, select) {
    const node = find(number);
    if (!node) return false;
    node.scrollIntoView({ block: "center", behavior: "instant" });
    node.focus();
    if (node.getRootNode().activeElement !== node) return false;
    if (select && node.select) node.select();
    else if (select) node.ownerDocument.getSelection().selectAllChildren(node);
    return true;
  }

  const changed = (node) => ["input", "change"].forEach((name) => node.dispatchEvent(new Event(name, { bubbles: true, composed: true })));

  function choose(number, text) {
    const node = find(number);
    const option = [...(node?.options ?? [])].find((item) => clean(item.text) === text);
    if (!option) return false;
    node.value = option.value;
    changed(node);
    return true;
  }

  // The fields of a sign-in form on this page. A form that makes an account has two passwords and is no sign-in.
  function login() {
    const all = [...document.querySelectorAll("input")].filter((node) => shown(node) && !node.disabled && !node.readOnly);
    const password = all.find((node) => guard(node) === "password" && node.autocomplete !== "new-password");
    const code = all.find((node) => guard(node) === "code");
    const near = password ? all.slice(0, all.indexOf(password)).filter((node) => node.form === password.form) : all;
    const named = (node) => /user|email|e-mail|login|account|identifier|phone/.test([node.type, node.name, node.id, node.autocomplete, labelOf(node)].join(" ").toLowerCase());
    const user = near.filter((node) => ["text", "email", "tel"].includes(node.type) && ["", "private"].includes(guard(node)) && !isSearch(node)).findLast((node) => password || named(node));
    return { user, password, code: password ? null : code };
  }

  // What the person sees before they type: the page, and where its form goes. Enter presses the first button of a form.
  function loginForm() {
    const fields = login();
    const { form } = fields.password ?? fields.code ?? fields.user ?? {};
    const button = form && [...document.querySelectorAll("button, input")].find((node) => node.form === form && ["submit", "image"].includes(node.type));
    const method = form ? (button && attr(button, "formmethod")) || attr(form, "method") : "";
    return {
      fields, form, method: method.toLowerCase(),
      shown: { site: location.origin, page: cut(location.pathname, 200), button: button ? cut(labelOf(button)) : "", action: form ? target((button && attr(button, "formaction")) || attr(form, "action")) : "" },
    };
  }

  // The value goes in with this call and only when the document is the one that the person saw. No script outside this
  // world gets the call.
  function sign({ shown: wanted, user, password, code }) {
    if (location.origin !== wanted.site) return "moved";
    const { fields, form, method, shown } = loginForm();
    const to = shown.action && new URL(shown.action).origin !== shown.site ? new URL(shown.action).origin : "";
    if (shown.page !== wanted.page || shown.button !== wanted.button || to !== wanted.sends_to) return "changed";
    if ((password || code) && method === "get") return "changed";
    // Many pages send the form with a script and name no method. Should the script fail, the values must not go in the address.
    if (form && !method) Element.prototype.setAttribute.call(form, "method", "post");
    const values = [[fields.user, user], [fields.password, password], [fields.code, code]].filter(([, value]) => value);
    if (!values.length || values.some(([node]) => !node)) return "changed";
    for (const [node, value] of values) {
      if (node !== fields.user) memory.guarded.set(node, guard(node));
      node.focus();
      node.value = value;
      changed(node);
    }
    return "";
  }

  // After the person used the page, what they typed is theirs. This covers the parts of the page from the same site too.
  function guardAll(root) {
    for (const node of root.querySelectorAll("*")) {
      if (writable(node) && (node.value || node.isContentEditable && clean(node.innerText)) && !guard(node)) memory.guarded.set(node, "private");
      if (node.shadowRoot) guardAll(node.shadowRoot);
      if (node.tagName === "IFRAME" && node.contentDocument) guardAll(node.contentDocument);
    }
    return true;
  }

  // The deepest element that this world can reach, through the parts of the page that have a document of their own.
  function deepest(pick) {
    for (let node = pick(document); ;) {
      const inner = node?.shadowRoot ?? node?.contentDocument;
      const next = inner && pick(inner, node);
      if (!next || next === node) return node;
      node = next;
    }
  }

  function under({ x, y }) {
    return deepest((root, owner) => {
      if (owner?.tagName === "IFRAME") {
        const box = owner.getBoundingClientRect();
        [x, y] = [x - box.x - owner.clientLeft, y - box.y - owner.clientTop];
      }
      return root.elementFromPoint(x, y);
    });
  }

  function control(node) {
    for (let at = node; at; at = at.parentElement ?? at.getRootNode().host) {
      if (at.tagName === "LABEL" && at.control) return at.control;
      if (at.matches(ACTIVE)) return at;
    }
    return null;
  }

  // A list shows its choices in a window of their own, which no picture has. So a click of the person only gives it the
  // focus, and an arrow key takes the next choice.
  function list({ by, ...point }) {
    const node = by === undefined ? control(under(point)) : deepest((root) => root.activeElement);
    if (node?.tagName !== "SELECT" || node.disabled || node.multiple || node.size > 1) return false;
    if (by === undefined) node.focus();
    if (!by) return true;
    let at = node.selectedIndex + by;
    while (node.options[at]?.disabled) at += by;
    if (node.options[at]) {
      node.selectedIndex = at;
      changed(node);
    }
    return true;
  }

  // What the person uses while they teach a task. The text of a guarded field stays here.
  function used(node) {
    const url = location.href;
    if (node?.tagName === "IFRAME") return { url, role: "frame", label: clean(node.src).split("/")[2] ?? "another site", guard: "frame" };
    const at = node && control(node);
    if (!at) {
      const words = clean(node?.innerText);
      return words && words.length <= LABEL ? { url, role: "text", label: words } : null;
    }
    const { user, password, code } = login();
    // A page that asks for the name first has no password yet, so its own words must say that it is a sign-in.
    const signs = () => /\b(sign|log)[ _-]?in\b|\bauth/i.test([location.href, document.title, ...[...document.querySelectorAll("h1, button")].map(labelOf)].join(" "));
    const kind = guard(at) || (at === user && (password || code || signs()) ? "sign-in" : "")
      // A box for one letter is a part of a code.
      || (writable(at) && at.maxLength === 1 ? "code" : "");
    const holds = at.tagName === "SELECT" ? at.selectedOptions[0]?.text : !writable(at) ? "" : at.isContentEditable ? at.innerText : at.value;
    return { url, role: roleOf(at), label: cut(labelOf(at) || clean(at.name)), guard: kind, text: kind ? "" : clean(holds), field: writable(at), lines: at.tagName === "TEXTAREA" };
  }

  switch (command) {
    case "read": return read();
    case "describe": return describe(input.element);
    case "point": return point(input.element);
    case "focus": return focus(input.element, input.select);
    case "choose": return choose(input.element, input.text);
    case "login": {
      const { fields, method, shown } = loginForm();
      return { ...shown, title: cut(clean(document.title)), get: method === "get", user: Boolean(fields.user), password: Boolean(fields.password), code: Boolean(fields.code) };
    }
    case "sign": return sign(input);
    case "guard": return guardAll(document);
    case "list": return list(input);
    case "under": return used(under(input));
    case "active": return used(deepest((root) => root.activeElement));
    case "place": return { url: location.href, title: clean(document.title) };
  }
}
