import { describe, expect, it } from "vitest";
import { daemonReplaced, LIST_FAIL_SAY_MS, LIST_STUCK_MS, listHealth, mayReload, RELOAD_GAP_MS } from "./listHealth";

describe("listHealth", () => {
  it("is quiet while lists land", () => {
    const h = listHealth();
    h.answered(0);
    h.landed();
    expect(h.failing(LIST_STUCK_MS * 2)).toBe(false);
    expect(h.stuck(LIST_STUCK_MS * 2)).toBe(false);
  });

  it("says a list that keeps failing while the daemon answers, and later calls the page stuck", () => {
    const h = listHealth();
    h.answered(0);
    h.landed();
    h.failed(1000, "boom");
    expect(h.failing(1000 + LIST_FAIL_SAY_MS - 1)).toBe(false);
    h.failed(3000, "boom again");
    expect(h.failing(1000 + LIST_FAIL_SAY_MS)).toBe(true);
    expect(h.error()).toBe("boom again");
    expect(h.stuck(1000 + LIST_STUCK_MS)).toBe(true);
    h.landed();
    expect(h.failing(1000 + LIST_STUCK_MS)).toBe(false);
  });

  it("calls a page stuck when the daemon answers and no list ever lands", () => {
    // The window after an update: pings answer, the bot list never arrives.
    const h = listHealth();
    h.answered(5000);
    expect(h.stuck(5000 + LIST_STUCK_MS - 1)).toBe(false);
    expect(h.stuck(5000 + LIST_STUCK_MS)).toBe(true);
  });

  it("blames nothing on the list while the daemon does not answer", () => {
    const h = listHealth();
    h.answered(0);
    h.failed(0, "x");
    h.unanswered();
    expect(h.failing(LIST_STUCK_MS)).toBe(false);
    expect(h.stuck(LIST_STUCK_MS)).toBe(false);
  });

  it("starts over with a new daemon", () => {
    const h = listHealth();
    h.answered(0);
    h.landed();
    h.restart(10000);
    expect(h.stuck(10000 + LIST_STUCK_MS)).toBe(true);
  });
});

describe("daemonReplaced", () => {
  it("is a different pid, not a first or a missing one", () => {
    expect(daemonReplaced(10, 11)).toBe(true);
    expect(daemonReplaced(10, 10)).toBe(false);
    expect(daemonReplaced(null, 11)).toBe(false);
    expect(daemonReplaced(10, null)).toBe(false);
  });
});

describe("mayReload", () => {
  it("reloads once in a while at most", () => {
    expect(mayReload(null, 0)).toBe(true);
    expect(mayReload(0, RELOAD_GAP_MS - 1)).toBe(false);
    expect(mayReload(0, RELOAD_GAP_MS)).toBe(true);
  });
});
