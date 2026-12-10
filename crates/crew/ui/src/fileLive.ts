import { useEffect, useRef, useState } from "react";
import { api } from "./api";
import type { FileStamp } from "./types";

/** How often a shown file is looked at. The look is a size and a time, not a read. */
export const WATCH_MS = 1000;
/** A change waits this long for the writer to stop before the file is read. */
export const SETTLE_MS = 300;
/** How long the lines a change touched stay marked. */
export const MARK_MS = 1800;
/** Past this many lines, or a middle this big, a change is read but not marked. */
const MARK_MAX_LINES = 5000;
const MARK_MAX_CELLS = 4_000_000;

/** A file as the poll tells it: there or gone, and what to compare. */
export function stampKey(stamp: FileStamp): string {
  return stamp.exists ? `${stamp.size}:${stamp.mtimeMs}` : "gone";
}

/**
 * Watches the file a panel shows while it is on screen. `version` goes up each
 * time the file changed (and settled) since it was last looked at, and `gone`
 * is true while a file that was there is not: one never found is not gone,
 * only missing, and says so where it is drawn; the caller reads again on a new `version`.
 * Nothing is asked while the window is hidden, and the first look after it
 * comes back catches whatever happened meanwhile.
 */
export function useFileWatch(
  path: string,
  near: { base: string; rel: string } | undefined,
): { version: number; gone: boolean } {
  const [state, setState] = useState({ version: 0, gone: false });
  const base = near?.base;
  const rel = near?.rel;
  const last = useRef<string | null>(null);

  useEffect(() => {
    let off = false;
    let settle = 0;
    last.current = null;
    // Whether the file was there at some look: only then can it be gone.
    let seen = false;
    const goneNow = (key: string) => {
      if (key !== "gone") seen = true;
      return key === "gone" && seen;
    };
    setState({ version: 0, gone: false });
    const look = async (): Promise<string | null> => {
      try {
        const stamp = await api.fileStamp(path, base && rel ? { base, rel } : undefined);
        return off ? null : stampKey(stamp);
      } catch {
        return null;
      }
    };
    const tick = async () => {
      if (document.hidden || settle) return;
      const key = await look();
      if (key == null) return;
      if (last.current == null) {
        last.current = key;
        setState((s) => ({ ...s, gone: goneNow(key) }));
        return;
      }
      if (key === last.current) return;
      // Something changed: wait for it to stop moving, then read once.
      settle = window.setTimeout(async () => {
        const again = await look();
        settle = 0;
        if (again == null) return;
        // Still moving: `last` stays, so the next look finds the change again.
        if (again !== key) return;
        last.current = key;
        setState((s) => ({ version: s.version + 1, gone: goneNow(key) }));
      }, SETTLE_MS);
    };
    void tick();
    const id = window.setInterval(() => void tick(), WATCH_MS);
    const wake = () => {
      if (!document.hidden) void tick();
    };
    document.addEventListener("visibilitychange", wake);
    return () => {
      off = true;
      window.clearInterval(id);
      window.clearTimeout(settle);
      document.removeEventListener("visibilitychange", wake);
    };
  }, [path, base, rel]);

  return state;
}

/** What a change did to a text, in the new text's lines and the old one's. */
export type LineDiff = {
  /** Lines (0-based, new text) that are added or changed. */
  marked: Set<number>;
  /** New lines that a removal sits just above: the line index, or the length at the end. */
  cuts: Set<number>;
  /** For each old line, where it is in the new text (the next line when it was removed). */
  moved: number[];
};

/**
 * The lines that differ between two texts, by a longest common subsequence of
 * what is left after the shared start and end. Null when the middle is too big
 * to compare in the time a change may take; the caller then keeps place by the
 * shared start and end alone.
 */
export function diffLines(before: string[], after: string[]): LineDiff | null {
  let head = 0;
  const min = Math.min(before.length, after.length);
  while (head < min && before[head] === after[head]) head++;
  let tail = 0;
  while (tail < min - head && before[before.length - 1 - tail] === after[after.length - 1 - tail]) tail++;
  const a = before.slice(head, before.length - tail);
  const b = after.slice(head, after.length - tail);
  const moved: number[] = [];
  for (let i = 0; i < head; i++) moved.push(i);
  const marked = new Set<number>();
  const cuts = new Set<number>();
  if (a.length * b.length > MARK_MAX_CELLS || after.length > MARK_MAX_LINES * 4) return null;
  // lcs[i][j]: the common length of a[i..] and b[j..].
  const w = b.length + 1;
  const lcs = new Uint32Array((a.length + 1) * w);
  for (let i = a.length - 1; i >= 0; i--) {
    for (let j = b.length - 1; j >= 0; j--) {
      lcs[i * w + j] = a[i] === b[j] ? lcs[(i + 1) * w + j + 1] + 1 : Math.max(lcs[(i + 1) * w + j], lcs[i * w + j + 1]);
    }
  }
  let i = 0;
  let j = 0;
  while (i < a.length || j < b.length) {
    if (i < a.length && j < b.length && a[i] === b[j]) {
      moved.push(head + j);
      i++;
      j++;
    } else if (j < b.length && (i === a.length || lcs[i * w + j + 1] >= lcs[(i + 1) * w + j])) {
      marked.add(head + j);
      j++;
    } else {
      // An old line is gone: it points at the next new line, and a line was cut there.
      moved.push(head + j);
      cuts.add(head + j);
      i++;
    }
  }
  for (let k = 0; k < tail; k++) moved.push(after.length - tail + k);
  // A line that was changed, not only added, is already marked; a cut right
  // beside a marked line adds nothing.
  for (const c of [...cuts]) if (marked.has(c) || marked.has(c - 1)) cuts.delete(c);
  return { marked, cuts, moved };
}

/** Whether a change is worth marking: nothing is, past a size. */
export function markable(lines: number): boolean {
  return lines <= MARK_MAX_LINES;
}
