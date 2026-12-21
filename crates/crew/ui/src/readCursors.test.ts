import { describe, expect, it } from "vitest";
import { CATCH_UP_MS, catchUpFrom, firstUnreadId, mergeRead, unreadDividerId } from "./readCursors";


describe("firstUnreadId", () => {
  const rows = [
    { id: "a", ts: 10, mine: false },
    { id: "b", ts: 20, mine: true },
    { id: "c", ts: 30, mine: false },
    { id: "d", ts: 40, mine: false },
  ];
  it("marks the first line after the cursor that is not the reader's own", () => {
    expect(firstUnreadId(rows, 15)).toBe("c");
  });
  it("marks nothing for a chat never read or already caught up", () => {
    expect(firstUnreadId(rows, 0)).toBeNull();
    expect(firstUnreadId(rows, 40)).toBeNull();
  });
});

describe("unreadDividerId", () => {
  const tail = [
    { id: "a", ts: 30, mine: false },
    { id: "b", ts: 40, mine: false },
  ];
  it("does not mark the first loaded line when the boundary is still above", () => {
    expect(unreadDividerId(tail, 10, 50)).toBeNull();
    expect(unreadDividerId(tail, 10, 0)).toBe("a");
    expect(unreadDividerId(tail, 35, 50)).toBe("b");
  });
});

describe("mergeRead", () => {
  it("keeps the later place of the two for each chat", () => {
    const phone = { "agent:a": 100, "agent:b": 500 };
    // The laptop read `a` further; `b` it saw less of; `c` only it has.
    const next = mergeRead(phone, { "agent:a": 900, "agent:b": 200, "agent:c": 50 });
    expect(next).toEqual({ "agent:a": 900, "agent:b": 500, "agent:c": 50 });
    expect(phone).toEqual({ "agent:a": 100, "agent:b": 500 });
  });

  it("gives back the same map when nothing moves", () => {
    const map = { "agent:a": 900 };
    expect(mergeRead(map, { "agent:a": 300 })).toBe(map);
    expect(mergeRead(map, null)).toBe(map);
    expect(mergeRead(map, "nope")).toBe(map);
    expect(mergeRead(map, { "agent:a": "late", "agent:b": -1, "agent:c": Infinity })).toBe(map);
  });
});

describe("catchUpFrom", () => {
  const read = 1_000_000;
  const away = read + CATCH_UP_MS;
  const bot = { id: "b", ts: read + 5, mine: false };
  it("starts at the last place read after a long absence with news", () => {
    expect(catchUpFrom([bot], read, away)).toBe(read);
  });
  it("waits for the full half hour", () => {
    expect(catchUpFrom([bot], read, away - 1)).toBeNull();
  });
  it("needs a line from the bot since", () => {
    expect(catchUpFrom([{ id: "m", ts: read - 5, mine: false }], read, away)).toBeNull();
    expect(catchUpFrom([], read, away)).toBeNull();
  });
  it("is off for a chat never read", () => {
    expect(catchUpFrom([bot], 0, away)).toBeNull();
  });
  it("offers a summary when the missed lines are still above the loaded page", () => {
    expect(catchUpFrom([], read, away, true)).toBe(read);
    const mine = { id: "u", ts: read + 1, mine: true };
    expect(catchUpFrom([mine], read, away, true)).toBeNull();
  });
  it("goes once the reader writes after that place", () => {
    const mine = { id: "u", ts: read + 9, mine: true };
    expect(catchUpFrom([bot, mine], read, away)).toBeNull();
    expect(catchUpFrom([{ id: "u0", ts: read - 1, mine: true }, bot], read, away)).toBe(read);
  });
});
