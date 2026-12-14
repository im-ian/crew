// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
import { isAway, watchAway } from "./away";

describe("watchAway", () => {
  afterEach(() => vi.restoreAllMocks());

  it("marks the page while it is hidden or not in front, and clears the mark after", () => {
    const focus = vi.spyOn(document, "hasFocus").mockReturnValue(true);
    const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
    const stop = watchAway();
    expect(isAway()).toBe(false);

    focus.mockReturnValue(false);
    window.dispatchEvent(new Event("blur"));
    expect(isAway()).toBe(true);

    focus.mockReturnValue(true);
    window.dispatchEvent(new Event("focus"));
    expect(isAway()).toBe(false);

    hidden.mockReturnValue(true);
    document.dispatchEvent(new Event("visibilitychange"));
    expect(isAway()).toBe(true);

    stop();
    expect(isAway()).toBe(false);
  });
});
