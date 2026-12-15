import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { clampPeek, PEEK_MIN, peekFloor, peekLayout, peekMax } from "./peekWidth";

describe("clampPeek", () => {
  it("keeps the default floor", () => {
    expect(clampPeek(100, 1200)).toBe(PEEK_MIN);
    expect(clampPeek(Number.NaN, 1200)).toBe(PEEK_MIN);
    expect(peekMax(0)).toBe(PEEK_MIN);
    expect(peekMax(Number.NaN)).toBe(PEEK_MIN);
  });

  it("widens up to 70% once the thread still has room", () => {
    // 1600 * 0.7 = 1120, and the thread still has 480, which is above 280.
    expect(peekMax(1600)).toBe(1120);
    expect(clampPeek(2000, 1600)).toBe(1120);
    expect(clampPeek(640.4, 1600)).toBe(640);
  });

  it("stops at the thread's minimum on a narrower column", () => {
    // 900 - 280 = 620, and 70% is 630, so the thread wins.
    expect(peekMax(900)).toBe(620);
    expect(clampPeek(800, 900)).toBe(620);
  });

  it("does not shrink the floor when the column is already tight", () => {
    expect(peekMax(500)).toBe(PEEK_MIN);
    expect(clampPeek(100, 500)).toBe(PEEK_MIN);
  });

  it("adds the side safe area on top of the floor, so a status bar does not eat the text", () => {
    expect(peekFloor(0)).toBe(PEEK_MIN);
    expect(peekFloor(84)).toBe(PEEK_MIN + 84);
    expect(clampPeek(100, 1200, 84)).toBe(PEEK_MIN + 84);
    // 900 - 280 = 620, and the floor is only 444, so the thread still wins.
    expect(peekMax(900, 84)).toBe(620);
  });

  it("covers the chat when both floors do not fit, and the window when the column is the narrow one", () => {
    expect(peekLayout(0)).toBe("side");
    expect(peekLayout(Number.NaN, 84)).toBe("side");
    // No inset: the column needs 360 + 280.
    expect(peekLayout(639)).toBe("cover");
    expect(peekLayout(640)).toBe("side");
    // A landscape status bar of 84px raises the floor to 444, so 700 no longer fits both.
    expect(peekLayout(700, 84)).toBe("cover");
    expect(peekLayout(400, 84)).toBe("screen");
    expect(peekLayout(800, 84)).toBe("side");
  });

  it("uses the same floor as the stylesheet", () => {
    const css = readFileSync(new URL("./styles.css", import.meta.url), "utf8");
    expect(css).toContain(`clamp(calc(${PEEK_MIN}px + var(--safe-right, 0px)), 42%, 480px)`);
  });
});
