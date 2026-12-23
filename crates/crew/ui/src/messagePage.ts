import type { ChatMessage, MessagesPage } from "./types";

/**
 * Where a chat's loaded rows start in its transcript, and how many rows the
 * transcript had when last asked. The window holds rows `start..total`.
 */
export type PageWindow = {
  start: number;
  total: number;
  /** What named the rows when the end was last asked for. */
  rev?: string;
  /** The page's `cut` when the rows were taken. */
  cut?: number;
};

/**
 * Old rows were removed since the window was taken: every index in it is off,
 * and the rows are taken again instead of merged.
 */
export function cutSince(win: PageWindow, page: MessagesPage): boolean {
  return (page.cut ?? 0) !== (win.cut ?? 0);
}

/** A card or an approval that still waits on the user. */
export function waiting(m: ChatMessage): boolean {
  return m.choice?.state === "pending" || m.secret?.state === "pending" || m.approval === "pending";
}

/**
 * Loaded rows kept while the reader stays at the bottom: one page, then up
 * to this, then back to one page. Past it the rows above are dropped.
 */
export const KEEP_ROWS = 400;

/**
 * Where a poll asks from: the last `tail` rows, and not above the window.
 * A card that still waits above that is named on the page, not pulled in,
 * so a long stay at the bottom can drop the rows above one page.
 */
export function pollStart(win: PageWindow, tail: number): number {
  return Math.max(win.start, win.total - tail);
}

/**
 * Cards above the new tail still sit in the loaded prefix. Take a fresh copy
 * of one that still waits. One that was waiting and is not named any more has
 * settled: `missing` is where to read that single row.
 */
export function patchSettled(
  rows: readonly ChatMessage[],
  winStart: number,
  pageStart: number,
  waitingNow: readonly ChatMessage[],
): { rows: ChatMessage[]; missing: { id: string; at: number }[] } {
  const fresh = new Map(waitingNow.map((m) => [m.id, m]));
  const missing: { id: string; at: number }[] = [];
  const next = rows.map((m, i) => {
    const at = winStart + i;
    if (at >= pageStart) return m;
    const got = fresh.get(m.id);
    if (got) return got;
    if (waiting(m)) missing.push({ id: m.id, at });
    return m;
  });
  return { rows: next, missing };
}

/**
 * Drop the prefix once `rows` is past `keep`, leaving `floor` at the end.
 * Waiting cards in the prefix are `held`: they stay, just not in the list.
 */
export function trimTail(
  win: PageWindow,
  rows: readonly ChatMessage[],
  keep: number,
  floor: number,
): { rows: ChatMessage[]; win: PageWindow; held: ChatMessage[] } {
  if (rows.length <= keep || floor >= rows.length) {
    return { rows: rows.slice(), win, held: [] };
  }
  const drop = rows.length - floor;
  return {
    rows: rows.slice(drop),
    win: { start: win.start + drop, total: win.total, rev: win.rev, cut: win.cut },
    held: rows.slice(0, drop).filter(waiting),
  };
}

/**
 * How far a stay at the bottom trims a chat. `filled` is how many rows it
 * took to fill the screen the last time the thread pulled older rows in
 * while at the bottom: a chat of mostly hidden lines (tool calls, notes
 * folded into one line) needs more than a page. Trimming below that left
 * the thread short, so it pulled the rows back in, and the next poll
 * trimmed them again, about once a second.
 */
export function trimBounds(pageRows: number, keepRows: number, filled: number): { keep: number; floor: number } {
  const floor = Math.max(pageRows, filled);
  return { floor, keep: Math.max(keepRows, floor + pageRows) };
}

/** Waiting cards above the loaded rows: the page's, plus any just trimmed off. */
export function heldWaiting(
  rows: readonly ChatMessage[],
  named: readonly ChatMessage[],
  trimmed: readonly ChatMessage[],
): ChatMessage[] {
  const inRows = new Set(rows.map((m) => m.id));
  const out: ChatMessage[] = [];
  const seen = new Set<string>();
  for (const m of [...named, ...trimmed]) {
    if (!waiting(m) || inRows.has(m.id) || seen.has(m.id)) continue;
    seen.add(m.id);
    out.push(m);
  }
  return out;
}

/** A time before this is from no working clock: the daemon's `FIRST_DAY`. */
export const FIRST_DAY = 1_577_836_800_000;

/**
 * Whether the daemon left `m` in place when it removed the rows older than
 * `cut`: what its `expired` does not take.
 */
export function outlives(m: ChatMessage, cut: number): boolean {
  const sending = m.choice?.delivery === "held" || m.choice?.delivery === "queued";
  return !cut || m.ts >= cut || m.ts < FIRST_DAY || !!m.queued || sending || waiting(m);
}

/** The window a page is on its own. */
export function windowOf(page: MessagesPage): PageWindow {
  return { start: page.start, total: page.total, rev: page.rev, cut: page.cut };
}

/**
 * A poll's page on top of what was loaded. A page that starts at or above
 * the window (the first one, a widened one, or a chat that was cleared) is
 * the whole window.
 */
export function mergeTail(
  win: PageWindow | undefined,
  rows: readonly ChatMessage[],
  page: MessagesPage,
): { rows: ChatMessage[]; win: PageWindow } {
  if (!win || page.start <= win.start || page.start - win.start > rows.length) {
    return { rows: page.messages, win: windowOf(page) };
  }
  return {
    rows: rows.slice(0, page.start - win.start).concat(page.messages),
    win: { start: win.start, total: page.total, rev: page.rev, cut: page.cut },
  };
}

/** Older rows that end where the window starts, put in front of it. */
export function mergeAbove(
  win: PageWindow,
  rows: readonly ChatMessage[],
  page: MessagesPage,
): { rows: ChatMessage[]; win: PageWindow } {
  if (page.start >= win.start) return { rows: rows.slice(), win };
  return { rows: page.messages.concat(rows), win: { start: page.start, total: win.total, cut: win.cut } };
}
