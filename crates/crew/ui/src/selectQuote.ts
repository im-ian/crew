/** What a drag in the chat offers: a reply to one message, or copy only. */

export type QuoteTarget = {
  id: string;
  from: string;
  who: string;
};

export type SelectRead = {
  text: string;
  reply: QuoteTarget | null;
  explain: boolean;
  /** Set when the selection crosses two messages. */
  cross: boolean;
};

const SKIP = "time, .msg-time, .thread-time, .msg-actions, .select-toolbar, .swipe-reply";
const BLOCK = new Set([
  "P",
  "DIV",
  "LI",
  "PRE",
  "TR",
  "TABLE",
  "UL",
  "OL",
  "H1",
  "H2",
  "H3",
  "H4",
  "H5",
  "H6",
  "BLOCKQUOTE",
]);

function elOf(node: Node | null): Element | null {
  if (!node) return null;
  return node instanceof Element ? node : node.parentElement;
}

function skipped(node: Node): boolean {
  const el = node instanceof Element ? node : node.parentElement;
  return !!el?.closest(SKIP);
}

function sliceText(node: Text, range: Range): string {
  const text = node.data;
  let start = 0;
  let end = text.length;
  if (node === range.startContainer) start = range.startOffset;
  if (node === range.endContainer) end = range.endOffset;
  if (end < start) return "";
  return text.slice(start, end);
}

/** The words inside one message, times and the hover chip left out. */
function messageText(root: Element, range: Range): string {
  let out = "";
  const visit = (node: Node, top: boolean) => {
    if (skipped(node)) return;
    if (node instanceof Element) {
      if (node.tagName === "BR") {
        out += "\n";
        return;
      }
      if ((node.tagName === "TD" || node.tagName === "TH") && out.length > 0 && !/[\n\t]$/.test(out)) {
        out += "\t";
      }
      const block = !top && BLOCK.has(node.tagName);
      if (block && out.length > 0 && !out.endsWith("\n")) out += "\n";
      for (const child of node.childNodes) visit(child, false);
      if (block && out.length > 0 && !out.endsWith("\n")) out += "\n";
      return;
    }
    if (node.nodeType !== Node.TEXT_NODE) return;
    if (typeof range.intersectsNode === "function" && !range.intersectsNode(node)) return;
    out += sliceText(node as Text, range);
  };
  visit(root, true);
  return out.replace(/[ \t]+\n/g, "\n").replace(/\n{3,}/g, "\n\n").trim();
}

function sameThread(a: Element, b: Element): Element | null {
  const thread = a.closest(".thread");
  if (!thread || !thread.contains(b)) return null;
  return thread;
}

function messagesTouched(range: Range): HTMLElement[] {
  const start = elOf(range.startContainer);
  const end = elOf(range.endContainer);
  if (!start || !end) return [];
  if (start.closest(".composer") || end.closest(".composer")) return [];
  if (start.closest(".choice-option") || end.closest(".choice-option")) return [];
  const a = start.closest<HTMLElement>("[data-msg-id]");
  const b = end.closest<HTMLElement>("[data-msg-id]");
  if (!a || !b) return [];
  const thread = sameThread(a, b);
  if (!thread) return [];
  if (a === b) return [a];
  const all = [...thread.querySelectorAll<HTMLElement>("[data-msg-id]")];
  const i = all.indexOf(a);
  const j = all.indexOf(b);
  if (i < 0 || j < 0) return [a, b];
  return all.slice(Math.min(i, j), Math.max(i, j) + 1);
}

/** Reply only in the open chat, not the other half of a split and not a side chat. */
function canReplyHere(msg: Element): boolean {
  if (msg.closest(".peek-thread")) return false;
  const section = msg.closest("section[data-slot]");
  const split = msg.closest(".chat-split");
  if (!section || !split) return true;
  const open = split.getAttribute("data-open");
  if (!open) return true;
  return section.getAttribute("data-slot") === open;
}

function hitsStreaming(range: Range, msg: Element): boolean {
  for (const node of msg.querySelectorAll(".streaming")) {
    if (typeof range.intersectsNode === "function" && range.intersectsNode(node)) return true;
  }
  return false;
}

/**
 * The offer for the current selection. Null while it is empty, only
 * whitespace, outside the chat, or on a choice button.
 */
export function readSelection(sel: Selection | null): SelectRead | null {
  if (!sel || sel.rangeCount === 0 || sel.isCollapsed) return null;
  const range = sel.getRangeAt(0);
  const messages = messagesTouched(range);
  if (!messages.length) return null;
  const text = messages
    .map((msg) => messageText(msg, range))
    .filter((part) => part.length > 0)
    .join("\n");
  if (!text.trim()) return null;
  const one = messages.length === 1 ? messages[0] : null;
  const from = one?.dataset.replyFrom ?? "";
  const id = one?.dataset.msgId ?? "";
  const streaming = one ? hitsStreaming(range, one) : false;
  // The other half of a split, and a side chat, can be copied. They cannot
  // be replied to, so the "pick one message" note would be a false hint.
  const replyHere = messages.every((msg) => canReplyHere(msg));
  const replyOk = !!one && replyHere && !!id && !!from && !streaming;
  const reply = replyOk
    ? { id, from, who: one?.dataset.replyWho || from }
    : null;
  return {
    text,
    reply,
    explain: !!reply && !one?.classList.contains("me"),
    cross: messages.length > 1 && replyHere,
  };
}

export type Box = { left: number; top: number; right: number; bottom: number };

function readBox(el: Element): Box {
  const r = el.getBoundingClientRect();
  return { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
}

function hasBox(box: Box): boolean {
  return box.right > box.left && box.bottom > box.top;
}

/** The header that belongs to this thread, not one in another pane. */
function chatHeader(thread: Element | null): Element | null {
  const wrap = thread?.parentElement;
  const prev = wrap?.classList.contains("thread-wrap") ? wrap.previousElementSibling : null;
  return prev instanceof HTMLElement && prev.tagName === "HEADER" ? prev : null;
}

/**
 * The pane the bar stays inside, its top under that chat's header. An unsplit
 * slot is display:contents, so its box is empty and would pin the bar to the
 * window's left edge: the thread (or the nearest ancestor that has a box) is
 * used instead. A split slot has a box, and that box holds its header.
 */
export function paneBox(anchor: Element | null): Box {
  const thread = anchor?.closest(".thread") ?? null;
  const box = areaBox(anchor, thread);
  if (!box) return { left: 0, top: 0, right: window.innerWidth, bottom: window.innerHeight };
  const head = chatHeader(thread);
  if (head) {
    const h = readBox(head);
    if (hasBox(h) && h.bottom > box.top && h.bottom < box.bottom) return { ...box, top: h.bottom };
  }
  return box;
}

/** The split slot, the thread, or the nearest ancestor with a box, in that order. */
function areaBox(anchor: Element | null, thread: Element | null): Box | null {
  const slot = anchor?.closest("section[data-slot]");
  if (slot && getComputedStyle(slot).display !== "contents") {
    const box = readBox(slot);
    if (hasBox(box)) return box;
  }
  for (let el = thread ?? anchor?.parentElement ?? null; el; el = el.parentElement) {
    const box = readBox(el);
    if (hasBox(box)) return box;
  }
  return null;
}

/** The bar above the selection, or below when the pane has no room above. Stays inside the pane. */
export function placeBar(
  sel: Box,
  pane: Box,
  bar: { width: number; height: number },
  gap = 8,
): { left: number; top: number; below: boolean } {
  const pad = 8;
  const room = Math.max(0, pane.right - pane.left - pad * 2);
  const width = Math.min(bar.width, room);
  let left = (sel.left + sel.right) / 2 - width / 2;
  left = Math.max(pane.left + pad, Math.min(left, pane.right - pad - width));
  const above = sel.top - gap - bar.height;
  const fitsAbove = above >= pane.top + 4;
  const top = fitsAbove ? above : Math.min(sel.bottom + gap, pane.bottom - 4 - bar.height);
  return { left, top, below: !fitsAbove };
}

/** Phone pills sit just above the composer box, so the thread does not move down. */
export function placePhone(
  box: Box,
  bar: { width: number; height: number },
  viewWidth: number,
): { left: number; top: number } {
  const top = Math.max(8, box.top - bar.height - 6);
  const maxLeft = Math.max(8, Math.min(box.right, viewWidth) - 8 - bar.width);
  const left = Math.max(8, Math.min(box.left + 12, maxLeft));
  return { left, top };
}

/** True when some of the selection is inside the pane the reader can see. */
export function rangeVisible(range: Range, pane: Box): boolean {
  const rects = range.getClientRects();
  for (let i = 0; i < rects.length; i++) {
    const r = rects[i];
    if (r.width === 0 && r.height === 0) continue;
    const x = Math.max(r.left, pane.left);
    const y = Math.max(r.top, pane.top);
    const right = Math.min(r.right, pane.right);
    const bottom = Math.min(r.bottom, pane.bottom);
    if (right - x > 1 && bottom - y > 1) return true;
  }
  return false;
}
