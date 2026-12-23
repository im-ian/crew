/**
 * @vitest-environment happy-dom
 */
import { describe, expect, it } from "vitest";
import { firstUnreadId, loadRead, mergeRead, saveRead, unreadDividerId } from "./readCursors";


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

describe("loadRead", () => {
  it("keeps a saved place and ignores a broken store", () => {
    localStorage.setItem("crew.read", JSON.stringify({ "agent:a": 1200, bad: "x", neg: -1 }));
    expect(loadRead()).toEqual({ "agent:a": 1200 });
    saveRead({ "agent:a": 1200, "group:g": 40 });
    expect(loadRead()).toEqual({ "agent:a": 1200, "group:g": 40 });
    localStorage.setItem("crew.read", "{");
    expect(loadRead()).toEqual({});
    localStorage.setItem("crew.read", "null");
    expect(loadRead()).toEqual({});
  });
});
