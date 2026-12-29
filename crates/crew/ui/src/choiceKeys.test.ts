import { describe, expect, it } from "vitest";
import { cardKey, type CardKeyPlace } from "./choiceKeys";

const at = (over: Partial<CardKeyPlace> = {}): CardKeyPlace => ({
  badges: ["A", "B", "C"],
  otherBadge: "D",
  summary: false,
  stacked: true,
  step: 0,
  total: 3,
  ...over,
});
const key = (code: string, k = "", shiftKey = false) => ({ code, key: k, shiftKey });

describe("cardKey", () => {
  it("picks by the badge letter, with any layout", () => {
    expect(cardKey(key("KeyB", "ㅠ"), at())).toEqual({ pick: 1 });
    expect(cardKey(key("KeyC", "c"), at())).toEqual({ pick: 2 });
  });

  it("picks by place with a number", () => {
    expect(cardKey(key("Digit1", "1"), at())).toEqual({ pick: 0 });
    expect(cardKey(key("Digit3", "3"), at())).toEqual({ pick: 2 });
    expect(cardKey(key("Digit4", "4"), at())).toBeNull();
  });

  it("matches a short label used as its own badge first", () => {
    const short = at({ badges: ["3", "1", "2"], otherBadge: "A" });
    expect(cardKey(key("Digit1", "1"), short)).toEqual({ pick: 1 });
    expect(cardKey(key("KeyA", "a"), short)).toEqual({ other: true });
  });

  it("A on a card past Z picks the first row, not the one badged 27", () => {
    const badges = [...Array.from({ length: 26 }, (_, i) => String.fromCharCode(65 + i)), "27", "28"];
    const long = at({ badges, otherBadge: "+" });
    expect(cardKey(key("KeyA", "a"), long)).toEqual({ pick: 0 });
    expect(cardKey(key("Digit2", "2"), long)).toEqual({ pick: 1 });
    expect(cardKey(key("Digit2", "2"), long)).not.toEqual({ pick: 26 });
  });

  it("goes to the typed answer with its letter or a slash", () => {
    expect(cardKey(key("KeyD", "d"), at())).toEqual({ other: true });
    expect(cardKey(key("Slash", "/"), at())).toEqual({ other: true });
    expect(cardKey(key("Slash", "/"), at({ otherBadge: null }))).toBeNull();
  });

  it("leaves other letters and shifted ones alone", () => {
    expect(cardKey(key("KeyZ", "z"), at())).toBeNull();
    expect(cardKey(key("KeyA", "A", true), at())).toBeNull();
  });

  it("picks nothing on the summary", () => {
    expect(cardKey(key("KeyA", "a"), at({ summary: true, step: 2 }))).toBeNull();
    expect(cardKey(key("Enter", "Enter"), at({ summary: true, step: 2 }))).toEqual({ enter: true });
  });

  it("turns the stack with Tab and lets go at its ends", () => {
    expect(cardKey(key("Tab", "Tab"), at())).toEqual({ turn: 1 });
    expect(cardKey(key("Tab", "Tab", true), at())).toBeNull();
    expect(cardKey(key("Tab", "Tab", true), at({ step: 1 }))).toEqual({ turn: -1 });
    expect(cardKey(key("Tab", "Tab"), at({ step: 2 }))).toBeNull();
    expect(cardKey(key("Tab", "Tab"), at({ stacked: false, total: 2 }))).toBeNull();
  });
});
