/**
 * Find in the file panel: where a query is in the file's lines, and which keys
 * the panel takes from the app's own shortcuts (⌘F is the app's search,
 * ⌘G the island's Go) while the focus is in it.
 */

/** One place the query is: a line (0-based) and the span in its text. */
export type FindHit = { line: number; start: number; end: number };

/** Past this many places the count shows "+" and no more are marked. */
export const FIND_MAX = 10000;

/**
 * Every place `query` is in `lines`, in order. Without `matchCase` the case is
 * ignored the Unicode way, and the spans are of the text as written.
 */
export function findHits(lines: string[], query: string, matchCase: boolean, max = FIND_MAX): FindHit[] {
  if (!query) return [];
  const escaped = query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const re = new RegExp(escaped, matchCase ? "gu" : "giu");
  const hits: FindHit[] = [];
  for (let line = 0; line < lines.length; line++) {
    const text = lines[line];
    if (text.length < query.length && matchCase) continue;
    re.lastIndex = 0;
    for (let m = re.exec(text); m; m = re.exec(text)) {
      hits.push({ line, start: m.index, end: m.index + m[0].length });
      if (hits.length >= max) return hits;
      // An empty match cannot happen (the query is not empty), but never loop on one.
      if (m[0].length === 0) re.lastIndex++;
    }
  }
  return hits;
}

/** The first hit on or after `line`, or the first of all. */
export function hitFrom(hits: FindHit[], line: number): number {
  if (!hits.length) return -1;
  const at = hits.findIndex((h) => h.line >= line);
  return at < 0 ? 0 : at;
}

/** The panel's own keys, by what they do there. */
export type FindKey = "open" | "next" | "prev" | "close";

/** What a key does in the find of the file panel, if anything. */
export function findKey(
  e: { key: string; metaKey?: boolean; ctrlKey?: boolean; altKey?: boolean; shiftKey?: boolean },
  open: boolean,
  inField: boolean,
): FindKey | null {
  const mod = (e.metaKey || e.ctrlKey) && !e.altKey;
  const key = e.key.toLowerCase();
  if (mod && key === "f" && !e.shiftKey) return "open";
  if (!open) return null;
  if (mod && key === "g") return e.shiftKey ? "prev" : "next";
  if (e.key === "Escape" && !mod) return "close";
  if (inField && e.key === "Enter" && !mod && !e.altKey) return e.shiftKey ? "prev" : "next";
  return null;
}

/**
 * Whether the file panel takes this key, so the app's shortcut leaves it: ⌘F
 * with the focus in a panel showing a text file (or on nothing, with one
 * open), and ⌘G, ⌘⇧G and Esc while its find is open. The composer's ⌘F stays
 * the app's search.
 */
export function fileViewTakesKey(e: KeyboardEvent, doc: Document = document): boolean {
  const target = e.target instanceof Element ? e.target : null;
  let view = target?.closest(".file-view") ?? null;
  if (!view && (!target || target === doc.body || target === doc.documentElement)) {
    view = doc.querySelector(".file-view");
  }
  if (!view || !view.querySelector(".file-code")) return false;
  const open = !!view.querySelector(".file-find");
  const what = findKey(e, open, false);
  return what !== null;
}
