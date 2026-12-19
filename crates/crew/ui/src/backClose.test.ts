/**
 * @vitest-environment happy-dom
 */
import { describe, expect, it, vi } from "vitest";
import { holdBack } from "./backClose";

describe("holdBack", () => {
  it("pushes an entry and calls back when it is popped", () => {
    const before = window.history.length;
    const onBack = vi.fn();
    const release = holdBack(onBack);
    expect(window.history.length).toBe(before + 1);
    expect(window.history.state.crewBack).toBe(true);
    window.history.replaceState(null, "");
    window.dispatchEvent(new PopStateEvent("popstate"));
    expect(onBack).toHaveBeenCalledTimes(1);
    release();
  });
  it("does not call back when released by closing", () => {
    const onBack = vi.fn();
    holdBack(onBack)();
    window.dispatchEvent(new PopStateEvent("popstate"));
    expect(onBack).not.toHaveBeenCalled();
  });
});
