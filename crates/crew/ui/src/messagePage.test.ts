import { describe, expect, it } from "vitest";
import { heldWaiting, KEEP_ROWS, mergeAbove, mergeTail, patchSettled, pollStart, trimBounds, trimTail } from "./messagePage";
import type { ChatMessage } from "./types";
import { ROW_ESTIMATE, ROW_GAP, rowOffsets } from "./virtualThread";

const row = (i: number, extra: Partial<ChatMessage> = {}): ChatMessage =>
  ({ id: `m${i}`, role: "assistant", from: "a", text: `${i}`, ts: 1000 + i, ...extra }) as ChatMessage;
const rows = (from: number, to: number) => Array.from({ length: to - from }, (_, k) => row(from + k));
const ids = (list: ChatMessage[]) => list.map((m) => m.id);

const pending = (i: number) => row(i, { choice: { id: "c", questions: [], state: "pending" } });

describe("pollStart", () => {
  it("asks for the last rows, never above the window", () => {
    expect(pollStart({ start: 800, total: 1000 }, 200)).toBe(800);
    expect(pollStart({ start: 400, total: 1000 }, 200)).toBe(800);
    expect(pollStart({ start: 0, total: 50 }, 200)).toBe(0);
  });

  it("does not reach back to a card that still waits", () => {
    expect(pollStart({ start: 400, total: 1000 }, 200)).toBe(800);
  });
});

describe("patchSettled", () => {
  it("refreshes a waiting card above the tail and names one that settled", () => {
    const loaded = rows(400, 1000);
    loaded[10] = pending(410);
    const fresh = pending(410);
    fresh.text = "still";
    const patched = patchSettled(loaded, 400, 800, [fresh]);
    expect(patched.rows[10].text).toBe("still");
    expect(patched.missing).toEqual([]);
    loaded[10] = pending(410);
    const gone = patchSettled(loaded, 400, 800, []);
    expect(gone.missing).toEqual([{ id: "m410", at: 410 }]);
    expect(gone.rows[400].id).toBe("m800");
  });
});

describe("trimTail", () => {
  it("keeps the last page once the loaded rows pass the hold", () => {
    const loaded = rows(0, KEEP_ROWS + 1);
    loaded[3] = pending(3);
    const trimmed = trimTail({ start: 100, total: 900, rev: "r" }, loaded, KEEP_ROWS, 200);
    expect(trimmed.rows).toHaveLength(200);
    expect(trimmed.win).toEqual({ start: 301, total: 900, rev: "r" });
    expect(ids(trimmed.held)).toEqual(["m3"]);
    const held = heldWaiting(trimmed.rows, [pending(3), pending(250)], trimmed.held);
    expect(ids(held)).toEqual(["m3"]);
  });

  it("leaves a page that still fits", () => {
    const loaded = rows(0, 200);
    const trimmed = trimTail({ start: 0, total: 200 }, loaded, KEEP_ROWS, 200);
    expect(trimmed.rows).toHaveLength(200);
    expect(trimmed.win.start).toBe(0);
    expect(trimmed.held).toEqual([]);
  });
});

describe("trimBounds", () => {
  it("trims a chat that fills the screen with one page back to one page", () => {
    expect(trimBounds(200, KEEP_ROWS, 0)).toEqual({ floor: 200, keep: KEEP_ROWS });
  });

  it("does not trim away the rows a chat of hidden lines needed to fill the screen", () => {
    // 600 rows, one in 25 a line that shows: the thread pulled them all in
    // at the bottom. Trimming them to 200 made it short again, and it pulled
    // them back in on every poll.
    const bounds = trimBounds(200, KEEP_ROWS, 618);
    expect(bounds).toEqual({ floor: 618, keep: 818 });
    const loaded = rows(0, 619);
    expect(trimTail({ start: 0, total: 619 }, loaded, bounds.keep, bounds.floor).rows).toHaveLength(619);
    // Far past it, the rows above the floor go, and the floor stays.
    const long = rows(0, 819);
    expect(trimTail({ start: 0, total: 819 }, long, bounds.keep, bounds.floor).rows).toHaveLength(618);
  });
});

describe("loaded height", () => {
  const height = (n: number) => rowOffsets(n, () => ROW_ESTIMATE, ROW_GAP)[n];
  it("opens on the last page instead of three thousand rows", () => {
    expect(height(3000)).toBe(329986);
    expect(height(200)).toBe(21986);
    expect(height(5000)).toBe(549986);
  });
});

describe("mergeTail", () => {
  it("keeps the older rows and takes the new tail", () => {
    const merged = mergeTail({ start: 400, total: 1000 }, rows(400, 1000), {
      messages: rows(800, 1003),
      start: 800,
      total: 1003,
    });
    expect(merged.win).toEqual({ start: 400, total: 1003 });
    expect(ids(merged.rows)).toEqual(ids(rows(400, 1003)));
  });

  it("takes a page that starts at or above the window whole", () => {
    const first = mergeTail(undefined, [], { messages: rows(800, 1000), start: 800, total: 1000 });
    expect(first.win).toEqual({ start: 800, total: 1000 });
    // A cleared chat: its new tail starts above the old window.
    const cleared = mergeTail({ start: 400, total: 1000 }, rows(400, 1000), { messages: rows(0, 3), start: 0, total: 3 });
    expect(ids(cleared.rows)).toEqual(["m0", "m1", "m2"]);
  });
});

describe("mergeAbove", () => {
  it("puts older rows in front", () => {
    const merged = mergeAbove({ start: 800, total: 1000 }, rows(800, 1000), { messages: rows(600, 800), start: 600, total: 1000 });
    expect(merged.win).toEqual({ start: 600, total: 1000 });
    expect(ids(merged.rows)).toEqual(ids(rows(600, 1000)));
  });

  it("ignores a page that is not above", () => {
    const merged = mergeAbove({ start: 800, total: 1000 }, rows(800, 1000), { messages: [], start: 800, total: 1000 });
    expect(merged.win).toEqual({ start: 800, total: 1000 });
  });

  it("keeps what named the rows, so the next poll can be answered unchanged", () => {
    const first = mergeTail(undefined, [], { messages: rows(800, 1000), start: 800, total: 1000, rev: "b-7" });
    expect(first.win.rev).toBe("b-7");
    const next = mergeTail(first.win, first.rows, { messages: rows(800, 1001), start: 800, total: 1001, rev: "b-9" });
    expect(next.win).toEqual({ start: 800, total: 1001, rev: "b-9" });
  });
});
