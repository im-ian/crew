import { describe, expect, it } from "vitest";
import { translate } from "./i18n";
import { regionNote } from "./pictureRegions";
import { nextRegionNumber, originalFor, pictureRef, sentBoxes, sentWhen, type PictureQuote } from "./sentMarks";

const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
  translate("ko", key, vars);

function quote(path: string, note: string, ts = 1_700_000_000_000, id = `q${ts}`): PictureQuote {
  return { id, path, ts, note };
}

describe("sent marks", () => {
  it("keeps every box on the original and skips another file", () => {
    const note = regionNote(
      40,
      20,
      [
        { x: 1, y: 2, w: 3, h: 4, n: 2, text: "둘째" },
        { x: 0, y: 0, w: 8, h: 8, n: 1, text: "" },
      ],
      "/tmp/marked.png",
    );
    const boxes = sentBoxes("/tmp/a.png", [
      quote("/tmp/other.png", note, 2),
      quote("/tmp/a.png", note, 3),
      quote("file:///tmp/a.png", note, 1),
    ]);
    expect(boxes.map((box) => [box.n, box.ts])).toEqual([
      [1, 1],
      [1, 3],
      [2, 1],
      [2, 3],
    ]);
    expect(boxes[0]?.text).toBe("");
    expect(boxes.find((box) => box.n === 2)?.text).toBe("둘째");
    expect(nextRegionNumber(boxes, [])).toBe(3);
    expect(nextRegionNumber(boxes, [{ x: 0, y: 0, w: 4, h: 4, n: 9 }])).toBe(10);
  });

  it("keeps two area 1s apart by the message, including a web address", () => {
    const note = (text: string) => regionNote(40, 20, [{ x: 1, y: 1, w: 4, h: 4, n: 1, text }], "/m.png");
    const url = "https://cdn.example/a.png";
    const boxes = sentBoxes(url, [
      { id: "m1", path: url, ts: 1, note: note("첫째") },
      { id: "m2", path: url, ts: 2, note: note("둘째") },
    ]);
    expect(boxes.map((box) => [box.id, box.at, box.n, box.text])).toEqual([
      ["m1", 0, 1, "첫째"],
      ["m2", 0, 1, "둘째"],
    ]);
    expect(pictureRef({ src: url })).toBe(url);
    expect(pictureRef({ path: "/tmp/a.png", src: url })).toBe("/tmp/a.png");
    expect(pictureRef({ src: "asset://localhost/tmp/a.png" })).toBe("");
    const marked = regionNote(10, 10, [{ x: 0, y: 0, w: 4, h: 4, text: "a" }], "/tmp/marked.png");
    expect(originalFor("/tmp/marked.png", [{ id: "m1", path: url, ts: 1, note: marked }], () => true)).toBe(url);
  });

  it("opens the original of a marked copy, and leaves the original alone", () => {
    const note = regionNote(10, 10, [{ x: 0, y: 0, w: 4, h: 4, text: "a" }], "/tmp/marked.png");
    const quotes = [quote("/tmp/a.png", note)];
    expect(originalFor("/tmp/marked.png", quotes, () => true)).toBe("/tmp/a.png");
    expect(originalFor("/tmp/marked.png", quotes, () => false)).toBeNull();
    expect(originalFor("/tmp/a.png", quotes, () => true)).toBeNull();
    expect(originalFor("/tmp/nope.png", quotes, () => true)).toBeNull();
  });

  it("says today without the date, and keeps the date after that", () => {
    const now = new Date(2026, 5, 2, 16, 12).getTime();
    const today = sentWhen(now, "ko", t, now);
    expect(today.startsWith("오늘 ")).toBe(true);
    expect(today.endsWith("에 보냈어요.")).toBe(true);
    expect(today).not.toContain("6월");
    const older = sentWhen(new Date(2026, 4, 1, 9, 5).getTime(), "ko", t, now);
    expect(older.startsWith("5월")).toBe(true);
    expect(older.endsWith("에 보냈어요.")).toBe(true);
  });
});
