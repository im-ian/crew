import { describe, expect, it } from "vitest";
import { dropPaneWidth, setPaneWidth } from "./paneWidth";

describe("the width kept for a bot's panel", () => {
  it("keeps one width for each bot, rounded", () => {
    let w = setPaneWidth({}, "a", 612.4);
    w = setPaneWidth(w, "b", 700);
    expect(w).toEqual({ a: 612, b: 700 });
  });

  it("changes nothing when the width is the same, so nothing re-renders", () => {
    const w = { a: 612 };
    expect(setPaneWidth(w, "a", 612)).toBe(w);
  });

  it("forgets a bot's width on null or on a close, and leaves the others", () => {
    const w = { a: 612, b: 700 };
    expect(setPaneWidth(w, "a", null)).toEqual({ b: 700 });
    expect(dropPaneWidth(w, "b")).toEqual({ a: 612 });
    expect(dropPaneWidth(w, "zzz")).toBe(w);
    expect(setPaneWidth(w, "a", Number.NaN)).toEqual({ b: 700 });
  });
});
