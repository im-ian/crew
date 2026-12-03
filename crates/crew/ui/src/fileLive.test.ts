import { describe, expect, it } from "vitest";
import { diffLines, stampKey } from "./fileLive";

const lines = (text: string) => text.split("\n");

describe("stampKey", () => {
  it("changes with the size or the time, and is one thing for a file that is gone", () => {
    expect(stampKey({ exists: true, size: 4, mtimeMs: 10 })).not.toBe(stampKey({ exists: true, size: 5, mtimeMs: 10 }));
    expect(stampKey({ exists: true, size: 4, mtimeMs: 10 })).not.toBe(stampKey({ exists: true, size: 4, mtimeMs: 11 }));
    expect(stampKey({ exists: false, size: 0, mtimeMs: 0 })).toBe("gone");
  });
});

describe("diffLines", () => {
  it("marks the lines that were added or changed, in the new text", () => {
    const diff = diffLines(lines("a\nb\nc\nd"), lines("a\nB\nc\nd\ne"))!;
    expect([...diff.marked].sort()).toEqual([1, 4]);
  });

  it("says where each old line went, so a place can be kept when lines are added above it", () => {
    const diff = diffLines(lines("a\nb\nc"), lines("x\ny\na\nb\nc"))!;
    expect([...diff.marked].sort()).toEqual([0, 1]);
    expect(diff.moved).toEqual([2, 3, 4]);
  });

  it("marks a removal by a cut above the line that followed it, and no line", () => {
    const diff = diffLines(lines("a\nb\nc\nd"), lines("a\nd"))!;
    expect(diff.marked.size).toBe(0);
    expect([...diff.cuts]).toEqual([1]);
    // `b` and `c` are gone: they point at the line that took their place.
    expect(diff.moved).toEqual([0, 1, 1, 1]);
  });

  it("puts a cut at the end when the last lines went", () => {
    const diff = diffLines(lines("a\nb\nc"), lines("a"))!;
    expect([...diff.cuts]).toEqual([1]);
  });

  it("finds a line moved down by an insertion in the middle", () => {
    const diff = diffLines(lines("a\nb\nc\nd\ne"), lines("a\nb\nNEW\nc\nd\ne"))!;
    expect([...diff.marked]).toEqual([2]);
    expect(diff.moved).toEqual([0, 1, 3, 4, 5]);
  });

  it("is nothing for the same text, and null where the comparison would take too long", () => {
    const same = diffLines(lines("a\nb"), lines("a\nb"))!;
    expect(same.marked.size + same.cuts.size).toBe(0);
    const big = Array.from({ length: 3000 }, (_, i) => `a${i}`);
    const other = Array.from({ length: 3000 }, (_, i) => `b${i}`);
    expect(diffLines(big, other)).toBeNull();
  });
});
