// The editing a box with @mention and #group chips needs. The composer and the typed
// answers on a question card share it, so a chip reads the same in both.
import type { ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { flushSync } from "react-dom";
import { botSearchText, groupOfBot } from "../botLabel";
import { groupLead, itemKey } from "../groups";
import { linkMarkdown, setEditorText } from "../inputLinks";
import { skillMark } from "../skillLine";
import {
  HANDLE_START,
  mentionMatches,
  resolveGroup,
  resolveMention,
  trimMentionPunct,
} from "../mentions";
import { nestSubs, type Nest } from "../subBots";
import type { AgentInfo, Group } from "../types";

/** A handle being typed, maybe empty, and one typed out, at the end of the text. */
const TYPING_HANDLE = new RegExp(`${HANDLE_START}([@#])(\\S*)$`);
const TYPED_HANDLE = new RegExp(`${HANDLE_START}([@#])(\\S+)$`);

/**
 * What was typed after `@` (a bot) or `#` (a group), and where that sign is
 * in the caret's text.
 */
export type MentionQuery = { start: number; query: string; sigil: "@" | "#" };

/** The `@query` or `#query` that `before`, the text up to the caret, ends with. */
export function mentionBefore(before: string): MentionQuery | null {
  const m = before.match(TYPING_HANDLE);
  if (!m) return null;
  return {
    start: before.length - m[3].length - 1,
    query: m[3],
    sigil: m[2] as "@" | "#",
  };
}

/** The `@query` or `#query` the caret sits at the end of, if any. */
export function mentionAtCaret(editor: HTMLElement | null): MentionQuery | null {
  const ctx = caretTextContext(editor);
  if (!ctx) return null;
  return mentionBefore(ctx.node.textContent?.slice(0, ctx.offset) ?? "");
}

/** How many bots from other groups a typed `@` still offers. */
const FAR_MATCHES = 8;
/** A bare `@` in a full group still shows this many outsiders under the line. */
const FAR_TAIL = 4;

/**
 * Outsiders after the open chat's group. A typed query keeps eight matches.
 * A bare `@` fills out today's eight rows while the group is smaller than
 * that, and keeps a short tail once the group itself already fills the menu.
 */
function farLimit(query: string, nearCount: number): number {
  if (query.trim()) return FAR_MATCHES;
  if (nearCount >= FAR_MATCHES) return FAR_TAIL;
  return FAR_MATCHES - nearCount;
}

/** Rail order. Bots the group does not list stay put, after the ones it does. */
function byRail(list: readonly AgentInfo[], home: Group | null): AgentInfo[] {
  if (!home) return [...list];
  const order = new Map(home.items.map((key, i) => [key, i]));
  return [...list].sort((a, b) => {
    const ia = order.get(itemKey("agent", a.id));
    const ib = order.get(itemKey("agent", b.id));
    if (ia == null && ib == null) return 0;
    if (ia == null) return 1;
    if (ib == null) return -1;
    return ia - ib;
  });
}

/**
 * The bots the @ menu offers for `query`, how many at the top sit with the
 * open chat, and which of those rows are sub bots tucked under their maker.
 * `skip` is the bot whose chat it is. Its own sub bots come first. The rest
 * of its group follows, every one of them, in the rail's order, with each
 * sub bot directly under the bot that made it. Other groups stay a short
 * list under a line, unless the query is narrowing them. The row shows the
 * group too, so the group's name finds it.
 */
export function mentionCandidates(
  agents: readonly AgentInfo[],
  groups: readonly Group[],
  query: string,
  skip?: string | null,
): { bots: AgentInfo[]; near: number; nests: (Nest | undefined)[] } {
  const q = query.toLowerCase();
  const found = agents.filter(
    (a) =>
      a.id !== skip &&
      (mentionMatches(a, query) || botSearchText(a, groups).toLowerCase().includes(q)),
  );
  const home = skip ? groupOfBot(groups, skip) : null;
  // `home.items` holds the group's own keys, so one lookup tells a groupmate.
  const mine: AgentInfo[] = [];
  const mates: AgentInfo[] = [];
  const far: AgentInfo[] = [];
  for (const a of found) {
    if (skip && a.sub?.made_by === skip) mine.push(a);
    else if (home && !a.remote && home.items.includes(itemKey("agent", a.id))) mates.push(a);
    else far.push(a);
  }
  const nested = nestSubs(
    byRail(mates, home).map((agent) => ({ id: agent.id, agent })),
    home ? groupLead(home) : null,
  ).map(({ item, nest }) => ({ item: item.agent, nest }));
  const nearRows = [
    ...byRail(mine, home).map((item) => ({ item, nest: undefined as Nest | undefined })),
    ...nested,
  ];
  const rows = [
    ...nearRows,
    ...far.slice(0, farLimit(query, nearRows.length)).map((item) => ({ item, nest: undefined as Nest | undefined })),
  ];
  return {
    bots: rows.map((row) => row.item),
    near: nearRows.length,
    nests: rows.map((row) => row.nest),
  };
}
/**
 * The bot or group a `@name` or `#name` typed out right before the caret
 * names, so a space after it can turn it into the chip.
 */
export function typedHandle(
  before: string,
  agents: readonly AgentInfo[],
  groups: readonly Group[],
): { agent: AgentInfo } | { group: Group } | null {
  const m = before.match(TYPED_HANDLE);
  const token = m ? trimMentionPunct(m[3]) : "";
  if (!token) return null;
  if (m![2] === "#") {
    const group = resolveGroup(token, groups);
    return group ? { group } : null;
  }
  const agent = resolveMention(token, agents);
  return agent ? { agent } : null;
}

export function insertChip(
  editor: HTMLElement | null,
  make: () => HTMLElement,
): boolean {
  const ctx = caretTextContext(editor);
  if (!ctx) return false;
  const prefix = ctx.node.textContent?.slice(0, ctx.offset) ?? "";
  const m = mentionBefore(prefix);
  if (!m) return false;
  const start = m.start;
  const range = document.createRange();
  range.setStart(ctx.node, start);
  range.setEnd(ctx.node, ctx.offset);
  range.deleteContents();
  const chip = make();
  range.insertNode(chip);
  const space = document.createTextNode("\u00a0");
  chip.after(space);
  const sel = window.getSelection();
  if (sel) {
    sel.removeAllRanges();
    const after = document.createRange();
    after.setStart(space, 1);
    after.collapse(true);
    sel.addRange(after);
  }
  return true;
}

export function renderChip(node: ReactNode): HTMLElement {
  const box = document.createElement("div");
  const root = createRoot(box);
  flushSync(() => {
    root.render(node);
  });
  const html = box.innerHTML;
  root.unmount();
  box.innerHTML = html;
  return box.firstElementChild as HTMLElement;
}

/** What the box holds as one thing: a chip or a link. */
const UNITS = "[data-mention], [data-group], [data-link], [data-skill]";

export function isEditorEmpty(el: HTMLElement): boolean {
  if (el.querySelector(UNITS)) return false;
  return !el.innerText.replace(/\u00a0/g, " ").trim();
}

/**
 * Empties an editor that holds only what WebKit leaves behind: a `<br>`, an
 * empty `<div>`, a zero-width space. The field draws its empty line itself
 * (`::before`), so a leftover `<br>` made a second one, with the placeholder
 * on top and the caret below it. Typed spaces, chips and pictures stay.
 * True when something was removed; a focused field keeps its caret.
 */
export function clearLeftovers(el: HTMLElement): boolean {
  if (!el.firstChild || el.querySelector(`${UNITS}, img`)) return false;
  if ((el.textContent ?? "").replace(/[\u200b\ufeff]/g, "") !== "") return false;
  el.replaceChildren();
  if (el.ownerDocument.activeElement === el) {
    const sel = el.ownerDocument.getSelection();
    if (sel) {
      const range = el.ownerDocument.createRange();
      range.setStart(el, 0);
      range.collapse(true);
      sel.removeAllRanges();
      sel.addRange(range);
    }
  }
  return true;
}

/**
 * Adds `extra` after whatever is already in the box. An empty box is filled.
 * A draft that already has chips is not rebuilt, so those chips stay.
 */
export function appendEditorText(el: HTMLElement, extra: string): void {
  if (!extra) return;
  const cur = serializeEditor(el);
  if (!cur.trim()) {
    setEditorText(el, extra);
    return;
  }
  const doc = el.ownerDocument;
  if (!cur.endsWith("\n")) el.append(doc.createElement("br"));
  extra.split("\n").forEach((line, i) => {
    if (i) el.append(doc.createElement("br"));
    if (line) el.append(doc.createTextNode(line));
  });
}

export function serializeEditor(root: HTMLElement): string {
  let s = "";
  function walk(node: Node): void {
    if (node.nodeType === Node.TEXT_NODE) {
      s += (node.textContent || "").replace(/\u00a0/g, " ");
      return;
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return;
    const el = node as HTMLElement;
    if (el.dataset.mention) {
      s += "@" + el.dataset.mention;
      return;
    }
    if (el.dataset.group) {
      s += "#" + el.dataset.group;
      return;
    }
    // Marked, not spelled out: the send says which `/name`s were picked.
    if (el.dataset.skill) {
      s += skillMark(el.dataset.skill);
      return;
    }
    if (el.dataset.link) {
      s += linkMarkdown(el.textContent || "", el.dataset.link);
      return;
    }
    if (el.tagName === "BR") {
      s += "\n";
      return;
    }
    const block = el !== root && (el.tagName === "DIV" || el.tagName === "P");
    if (block && s.length > 0 && !s.endsWith("\n")) s += "\n";
    Array.from(el.childNodes).forEach(walk);
  }
  walk(root);
  return s.replace(/\n+$/, "");
}

export function caretTextContext(
  editor: HTMLElement | null,
): { node: Text; offset: number } | null {
  if (!editor) return null;
  const sel = window.getSelection();
  if (!sel || !sel.rangeCount) return null;
  const r = sel.getRangeAt(0);
  if (!editor.contains(r.startContainer) && editor !== r.startContainer) {
    return null;
  }
  let node: Node | null = r.startContainer;
  let offset = r.startOffset;
  if (node.nodeType === Node.ELEMENT_NODE) {
    const children = node.childNodes;
    if (offset > 0 && children[offset - 1]?.nodeType === Node.TEXT_NODE) {
      node = children[offset - 1];
      offset = node.textContent?.length ?? 0;
    } else if (children[offset]?.nodeType === Node.TEXT_NODE) {
      node = children[offset];
      offset = 0;
    } else {
      return null;
    }
  }
  if (!node || node.nodeType !== Node.TEXT_NODE) return null;
  return { node: node as Text, offset };
}
