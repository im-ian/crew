// Links in the boxes people type in: the composer and the typed answers on a question card.
// A link is one piece of the box, like a @mention chip: it reads as the words with a link
// colour, cannot be edited into, and goes out as `[words](address)`, which the bubble and
// the bot both read as a link.

/** The address a link may point to. Anything else (`javascript:`, `data:`, a path) is not a link. */
const HREF = /^(?:https?:\/\/|mailto:)[^\s<>"'`\\\u0000-\u001f]+$/i;
const MAX_HREF = 2000;
const MAX_TEXT = 200;

/** The address as it will be kept, or null when it is not one a link may carry. */
export function safeHref(raw: string | null | undefined): string | null {
  const s = (raw ?? "").trim();
  if (!s || s.length > MAX_HREF || !HREF.test(s)) return null;
  try {
    new URL(s);
  } catch {
    return null;
  }
  return s;
}

/** The pasted text when it is one address and nothing else. */
export function loneAddress(text: string | null | undefined): string | null {
  const s = (text ?? "").trim();
  if (!s || /\s/.test(s)) return null;
  return safeHref(s);
}

export type Piece = { text: string } | { link: { text: string; href: string } };

/** `[words](address)` for a link, with what would end the words or the address written safely. */
export function linkMarkdown(text: string, href: string): string {
  const words = text.replace(/\s+/g, " ").replace(/[\\[\]]/g, (c) => "\\" + c);
  return `[${words}](${href.replace(/\(/g, "%28").replace(/\)/g, "%29")})`;
}

const LINK_MD = /\[((?:\\.|[^[\]\\\n])+)\]\(((?:https?:\/\/|mailto:)[^\s()<>]+)\)/gi;

/** A line of text split at the `[words](address)` links in it. */
export function linkPieces(text: string): Piece[] {
  const out: Piece[] = [];
  let at = 0;
  for (const m of text.matchAll(LINK_MD)) {
    const href = safeHref(m[2]);
    const words = m[1].replace(/\\(.)/g, "$1");
    if (!href || !words.trim() || words.length > MAX_TEXT) continue;
    if (m.index > at) out.push({ text: text.slice(at, m.index) });
    out.push({ link: { text: words, href } });
    at = m.index + m[0].length;
  }
  if (at < text.length || !out.length) out.push({ text: text.slice(at) });
  return out;
}

/** The link as the box holds it: its words, in one piece that the caret cannot enter. */
export function linkEl(text: string, href: string, doc: Document = document): HTMLElement {
  const el = doc.createElement("span");
  el.className = "input-link";
  el.contentEditable = "false";
  el.setAttribute("role", "link");
  el.dataset.link = href;
  el.textContent = text;
  return el;
}

/** Text and links as nodes: a new line as a `<br>`, the way the box keeps one. */
export function piecesNodes(pieces: Piece[], doc: Document = document): Node[] {
  const nodes: Node[] = [];
  for (const p of pieces) {
    if ("link" in p) {
      nodes.push(linkEl(p.link.text, p.link.href, doc));
      continue;
    }
    p.text.split("\n").forEach((line, i) => {
      if (i) nodes.push(doc.createElement("br"));
      if (line) nodes.push(doc.createTextNode(line));
    });
  }
  return nodes;
}

/** Fills a box with `text`, its `[words](address)` links as links. */
export function setEditorText(el: HTMLElement, text: string): void {
  el.replaceChildren();
  for (const p of linkPieces(text)) {
    if ("link" in p) el.append(linkEl(p.link.text, p.link.href, el.ownerDocument));
    else if (p.text) el.append(p.text);
  }
}

function collapse(s: string): string {
  return s.replace(/\s+/g, " ").trim();
}

/**
 * The links in what was copied from a mail, a page or a document, in order. A link whose
 * words are an address themselves stays as the address that was typed, and so does one
 * with no words or whose address a link may not carry.
 */
export function htmlLinks(html: string): { text: string; href: string }[] {
  if (!html || !/<a[\s>]/i.test(html)) return [];
  const doc = new DOMParser().parseFromString(html, "text/html");
  const out: { text: string; href: string }[] = [];
  for (const a of Array.from(doc.querySelectorAll("a[href]"))) {
    const href = safeHref(a.getAttribute("href"));
    const text = collapse(a.textContent ?? "");
    if (!href || !text || text.length > MAX_TEXT) continue;
    if (/^(?:https?:\/\/|mailto:)/i.test(text) || /^www\./i.test(text)) continue;
    out.push({ text, href });
  }
  return out;
}

/** `text` as a pattern that takes any run of spaces where the source had another. */
function looseText(text: string): RegExp {
  const body = text
    .split(/\s+/)
    .map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"))
    .join("\\s+");
  return new RegExp(body);
}

/**
 * The pasted words with their links set in. The plain text keeps its own lines and
 * spaces; each link's words are found in it, in the order the links came. Null when
 * no link could be set.
 */
export function pasteSegments(plain: string, html: string): Piece[] | null {
  const links = htmlLinks(html);
  if (!links.length) return null;
  const out: Piece[] = [];
  let at = 0;
  let placed = 0;
  for (const link of links) {
    const rest = plain.slice(at);
    const hit = looseText(link.text).exec(rest);
    if (!hit) continue;
    const start = at + hit.index;
    if (start > at) out.push({ text: plain.slice(at, start) });
    out.push({ link });
    at = start + hit[0].length;
    placed += 1;
  }
  if (!placed) return null;
  if (at < plain.length) out.push({ text: plain.slice(at) });
  return out;
}

/** What a selection holds, when it is one line of plain words a link can be made of. */
function selectedWords(range: Range): string | null {
  if (range.collapsed) return null;
  const frag = range.cloneContents();
  if (frag.querySelector("*")) return null;
  const text = (frag.textContent ?? "").replace(/ /g, " ");
  if (/[\n\r]/.test(text) || !text.trim() || text.trim().length > MAX_TEXT) return null;
  return text;
}

function caretAfter(node: Node): void {
  const doc = node.ownerDocument;
  const sel = doc?.getSelection();
  if (!doc || !sel) return;
  const r = doc.createRange();
  r.setStartAfter(node);
  r.collapse(true);
  sel.removeAllRanges();
  sel.addRange(r);
}

/** A link at the end of a line needs a text node after it, or the caret has nowhere to be. */
function roomAfter(link: Element): Node {
  const next = link.nextSibling;
  if (next && next.nodeType === Node.TEXT_NODE) return next;
  const space = link.ownerDocument.createTextNode(" ");
  link.after(space);
  return space;
}

function inputEvent(el: HTMLElement): void {
  el.dispatchEvent(new Event("input", { bubbles: true }));
}

/**
 * Takes what was pasted into `el` when it holds a link: copied words that carry
 * links keep them, and an address pasted over a line of selected words makes
 * them its link. True when it was handled; false leaves the paste to plain text.
 */
export function pasteLinks(el: HTMLElement, data: DataTransfer | null): boolean {
  if (!data) return false;
  const doc = el.ownerDocument;
  const sel = doc.getSelection();
  if (!sel || !sel.rangeCount) return false;
  const range = sel.getRangeAt(0);
  if (!el.contains(range.commonAncestorContainer)) return false;
  const plain = data.getData("text/plain");

  const href = loneAddress(plain);
  const words = href ? selectedWords(range) : null;
  if (href && words) {
    const lead = words.match(/^\s*/)![0];
    const trail = words.match(/\s*$/)![0];
    range.deleteContents();
    const link = linkEl(words.trim(), href, doc);
    const nodes: Node[] = [];
    if (lead) nodes.push(doc.createTextNode(lead));
    nodes.push(link);
    if (trail) nodes.push(doc.createTextNode(trail));
    for (const n of nodes.reverse()) range.insertNode(n);
    caretAfter(trail ? link.nextSibling! : roomAfter(link));
    inputEvent(el);
    return true;
  }

  const pieces = pasteSegments(plain, data.getData("text/html"));
  if (!pieces) return false;
  range.deleteContents();
  const nodes = piecesNodes(pieces, doc);
  for (const n of [...nodes].reverse()) range.insertNode(n);
  const last = nodes[nodes.length - 1];
  caretAfter(last instanceof HTMLElement && last.dataset.link ? roomAfter(last) : last);
  inputEvent(el);
  return true;
}
