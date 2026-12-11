import { describe, expect, it } from "vitest";
import { findHits, findKey, hitFrom } from "./fileFind";

describe("findHits", () => {
  const lines = ["const Foo = foo();", "", "FOO.bar(a.b)", "nothing here"];

  it("finds every place, the case ignored unless asked", () => {
    expect(findHits(lines, "foo", false)).toEqual([
      { line: 0, start: 6, end: 9 },
      { line: 0, start: 12, end: 15 },
      { line: 2, start: 0, end: 3 },
    ]);
    expect(findHits(lines, "foo", true)).toEqual([{ line: 0, start: 12, end: 15 }]);
  });

  it("reads the query as text, not a pattern", () => {
    expect(findHits(lines, "a.b", false)).toEqual([{ line: 2, start: 8, end: 11 }]);
    expect(findHits(lines, "(", false).map((h) => h.line)).toEqual([0, 2]);
    expect(findHits(["a\\b [x]"], "\\b [", false)).toEqual([{ line: 0, start: 1, end: 5 }]);
  });

  it("finds nothing for nothing, and stops at the cap", () => {
    expect(findHits(lines, "", false)).toEqual([]);
    expect(findHits(["aaaa", "aaaa"], "a", false, 5)).toHaveLength(5);
  });

  it("keeps the spans of the text as written past letters outside ASCII", () => {
    expect(findHits(["가나 ÉCOLE école"], "école", false)).toEqual([
      { line: 0, start: 3, end: 8 },
      { line: 0, start: 9, end: 14 },
    ]);
    expect(findHits(["😀 hi"], "hi", false)).toEqual([{ line: 0, start: 3, end: 5 }]);
  });
});

describe("hitFrom", () => {
  const hits = [
    { line: 2, start: 0, end: 1 },
    { line: 9, start: 0, end: 1 },
  ];
  it("starts from the first hit in view, or the first of all past the last", () => {
    expect(hitFrom(hits, 0)).toBe(0);
    expect(hitFrom(hits, 3)).toBe(1);
    expect(hitFrom(hits, 20)).toBe(0);
    expect(hitFrom([], 0)).toBe(-1);
  });
});

describe("findKey", () => {
  it("opens on ⌘F or Ctrl+F, and steps or closes only while open", () => {
    expect(findKey({ key: "f", metaKey: true }, false, false)).toBe("open");
    expect(findKey({ key: "f", ctrlKey: true }, false, false)).toBe("open");
    expect(findKey({ key: "F", metaKey: true, shiftKey: true }, false, false)).toBeNull();
    expect(findKey({ key: "g", metaKey: true }, false, false)).toBeNull();
    expect(findKey({ key: "Escape" }, false, false)).toBeNull();
    expect(findKey({ key: "g", metaKey: true }, true, false)).toBe("next");
    expect(findKey({ key: "G", metaKey: true, shiftKey: true }, true, false)).toBe("prev");
    expect(findKey({ key: "Escape" }, true, false)).toBe("close");
  });

  it("takes Enter only in its own field", () => {
    expect(findKey({ key: "Enter" }, true, true)).toBe("next");
    expect(findKey({ key: "Enter", shiftKey: true }, true, true)).toBe("prev");
    expect(findKey({ key: "Enter" }, true, false)).toBeNull();
  });
});
