import { describe, expect, it } from "vitest";
import { versionLines } from "./daemonVersion";

describe("versionLines", () => {
  it("names the Mac's Crew, and the page only when the two differ", () => {
    expect(versionLines(null, "0.21.0")).toEqual({ current: null, stale: null });
    expect(versionLines("  ", "0.21.0")).toEqual({ current: null, stale: null });
    expect(versionLines("0.22.0", "0.22.0")).toEqual({ current: "0.22.0", stale: null });
    expect(versionLines(" 0.22.0 ", "0.22.0")).toEqual({ current: "0.22.0", stale: null });
    expect(versionLines("0.22.0", "0.21.0")).toEqual({ current: "0.22.0", stale: "0.21.0" });
    expect(versionLines("0.22.0", "")).toEqual({ current: "0.22.0", stale: null });
  });
});
