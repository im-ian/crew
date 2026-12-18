import { describe, expect, it } from "vitest";
import { dateLabel, groupByDay, parseQuote } from "./feedbackFeed";

describe("parseQuote", () => {
  it("takes a picture out of the words", () => {
    const q = parseQuote("헤더를 바꿨어요. ![칩](/tmp/shots/chip.png) 확인해 주세요.");
    expect(q.text).toBe("헤더를 바꿨어요. 확인해 주세요.");
    expect(q.pictures).toEqual([{ alt: "칩", href: "/tmp/shots/chip.png" }]);
  });
  it("keeps only the alt of a link that is not a picture", () => {
    const q = parseQuote("봐 주세요 ![문서](/tmp/a.md)");
    expect(q.text).toBe("봐 주세요 문서");
    expect(q.pictures).toEqual([]);
  });
  it("shows the alt of a picture the quote cut off, and drops one with no alt", () => {
    expect(parseQuote("끝났어요 ![캡처](/Users/me/shots/ab").text).toBe("끝났어요 캡처");
    expect(parseQuote("끝났어요 ![캡").text).toBe("끝났어요");
    expect(parseQuote("끝났어요 ![](/Users/me").text).toBe("끝났어요");
  });
  it("leaves plain text alone", () => {
    expect(parseQuote("PR #612 올렸어요.")).toEqual({ text: "PR #612 올렸어요.", pictures: [] });
    expect(parseQuote(undefined)).toEqual({ text: "", pictures: [] });
  });
});

describe("groupByDay", () => {
  const now = new Date(2026, 11, 18, 12);
  const at = (d: number, h: number) => new Date(2026, 11, d, h).getTime();
  const m = (id: string, ts: number) => ({ id, up: true, ts });
  it("groups newest first as today, yesterday, then dates", () => {
    const days = groupByDay([m("a", at(16, 9)), m("b", at(18, 8)), m("c", at(17, 10)), m("d", at(18, 11))], now);
    expect(days.map((d) => d.kind)).toEqual(["today", "yesterday", "date"]);
    expect(days[0].marks.map((x) => x.id)).toEqual(["d", "b"]);
  });
  it("labels a date with its weekday", () => {
    expect(dateLabel(new Date(2026, 11, 16), "ko")).toBe("12월 16일(수)");
  });
});
