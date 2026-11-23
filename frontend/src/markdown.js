// A small Markdown reader for bot replies. It makes DOM nodes only, never HTML text, so a reply cannot add script or style.
// It knows what chat replies use: paragraphs, headings, lists, quotes, code blocks, inline code, bold, italic, and links.

const FENCE = /^\s*```\s*([\w+#.-]*)\s*$/;
const HEADING = /^(#{1,4})\s+(.*)$/;
const BULLET = /^\s*[-*•]\s+(.*)$/;
const NUMBERED = /^\s*(\d{1,3})[.)]\s+(.*)$/;
const QUOTE = /^\s*>\s?(.*)$/;
// Code first, so marks inside code stay as text. A bare link ends before closing punctuation.
const INLINE = /(`[^`\n]+`)|\[([^\]\n]+)\]\((https?:\/\/[^\s)]+)\)|(https?:\/\/[^\s<>()]+[^\s<>().,;:!?'"])|\*\*([^*\n]+)\*\*|__([^_\n]+)__|\*([^*\n]+)\*|(?<![\w])_([^_\n]+)_(?![\w])/g;

function mdNode(tag, className, ...children) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  node.append(...children);
  return node;
}

function mdInline(text, actions) {
  const nodes = [];
  let at = 0;
  for (const match of text.matchAll(INLINE)) {
    if (match.index > at) nodes.push(text.slice(at, match.index));
    const [whole, code, label, url, bare, bold, bold2, italic, italic2] = match;
    if (code) nodes.push(mdNode("code", "", code.slice(1, -1)));
    else if (label) nodes.push(mdLink(label, url, actions));
    else if (bare) nodes.push(mdLink(bare, bare, actions));
    else if (bold ?? bold2) nodes.push(mdNode("strong", "", ...mdInline(bold ?? bold2, actions)));
    else if (italic ?? italic2) nodes.push(mdNode("em", "", ...mdInline(italic ?? italic2, actions)));
    else nodes.push(whole);
    at = match.index + whole.length;
  }
  if (at < text.length) nodes.push(text.slice(at));
  return nodes;
}

function mdLink(label, url, actions) {
  const link = mdNode("a", "", label);
  link.href = url;
  link.title = url;
  link.addEventListener("click", (event) => { event.preventDefault(); actions.open(url); });
  return link;
}

function mdLines(lines, actions) {
  const nodes = [];
  lines.forEach((line, index) => {
    if (index) nodes.push(document.createElement("br"));
    nodes.push(...mdInline(line, actions));
  });
  return nodes;
}

function mdCode(language, code, actions) {
  const copy = mdNode("button", "code-copy", "Copy");
  copy.type = "button";
  copy.addEventListener("click", () => actions.copy(code, copy));
  return mdNode("div", "code-block",
    mdNode("div", "code-head", mdNode("span", "", language || "code"), copy),
    mdNode("pre", "", mdNode("code", "", code)));
}

// Returns the nodes for one reply. actions.open(url) opens a link and actions.copy(text, button) copies code.
function markdown(text, actions) {
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  const blocks = [];
  let index = 0;
  const take = (pattern) => {
    const group = [];
    while (index < lines.length && pattern.test(lines[index])) group.push(lines[index++].match(pattern));
    return group;
  };
  while (index < lines.length) {
    const line = lines[index];
    const fence = line.match(FENCE);
    if (fence) {
      const code = [];
      index += 1;
      while (index < lines.length && !FENCE.test(lines[index])) code.push(lines[index++]);
      index += 1;
      blocks.push(mdCode(fence[1], code.join("\n"), actions));
    } else if (!line.trim()) {
      index += 1;
    } else if (HEADING.test(line)) {
      const [, marks, title] = line.match(HEADING);
      blocks.push(mdNode(marks.length === 1 ? "h3" : "h4", "", ...mdInline(title, actions)));
      index += 1;
    } else if (BULLET.test(line)) {
      blocks.push(mdNode("ul", "", ...take(BULLET).map((m) => mdNode("li", "", ...mdInline(m[1], actions)))));
    } else if (NUMBERED.test(line)) {
      const items = take(NUMBERED);
      const list = mdNode("ol", "", ...items.map((m) => mdNode("li", "", ...mdInline(m[2], actions))));
      list.start = Number(items[0][1]);
      blocks.push(list);
    } else if (QUOTE.test(line)) {
      blocks.push(mdNode("blockquote", "", ...mdLines(take(QUOTE).map((m) => m[1]), actions)));
    } else {
      const paragraph = [];
      while (index < lines.length && lines[index].trim() && ![FENCE, HEADING, BULLET, NUMBERED, QUOTE].some((p) => p.test(lines[index]))) {
        paragraph.push(lines[index++]);
      }
      blocks.push(mdNode("p", "", ...mdLines(paragraph, actions)));
    }
  }
  return blocks;
}
