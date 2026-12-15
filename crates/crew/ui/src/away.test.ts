// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
import { isAway, watchAway } from "./away";

describe("watchAway", () => {
  afterEach(() => vi.restoreAllMocks());

  it("marks the page only while it is hidden, and clears the mark after", () => {
    const focus = vi.spyOn(document, "hasFocus").mockReturnValue(true);
    const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
    const stop = watchAway();
    expect(isAway()).toBe(false);

    // Another app in front, this window still on screen: its loops keep going.
    focus.mockReturnValue(false);
    window.dispatchEvent(new Event("blur"));
    expect(isAway()).toBe(false);

    hidden.mockReturnValue(true);
    document.dispatchEvent(new Event("visibilitychange"));
    expect(isAway()).toBe(true);

    hidden.mockReturnValue(false);
    document.dispatchEvent(new Event("visibilitychange"));
    expect(isAway()).toBe(false);

    hidden.mockReturnValue(true);
    document.dispatchEvent(new Event("visibilitychange"));
    stop();
    expect(isAway()).toBe(false);
  });
});
