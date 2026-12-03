import { describe, expect, it } from "vitest";
import type { FileTabs } from "./fileRef";
import { keepPanels, restorePanels, type PanelsKept } from "./panelsKept";

const files: FileTabs = {
  list: [{ path: "/p/인사평가.xlsx" }, { path: "/p/notes.md", line: 3 }],
  at: 1,
};
const everyone = () => true;

describe("the panel kept for each bot", () => {
  it("gives a bot back the file it was left on, tabs and all", () => {
    const kept = keepPanels(new Map(), "a", { file: files, peek: null });
    expect(restorePanels(kept, "a", everyone)).toEqual({ file: files, peek: null });
  });

  it("is for that bot alone", () => {
    const kept = keepPanels(new Map(), "a", { file: files, peek: null });
    expect(restorePanels(kept, "b", everyone)).toEqual({ file: null, peek: null });
    expect(restorePanels(kept, null, everyone)).toEqual({ file: null, peek: null });
  });

  it("keeps nothing for a bot left with no panel open, and forgets what it had", () => {
    let kept: PanelsKept = keepPanels(new Map(), "a", { file: files, peek: null });
    kept = keepPanels(kept, "a", { file: null, peek: null });
    expect(kept.has("a")).toBe(false);
    expect(restorePanels(kept, "a", everyone)).toEqual({ file: null, peek: null });
  });

  it("brings a side chat back at the bottom, not flashing the run it was opened on", () => {
    const kept = keepPanels(new Map(), "a", {
      file: null,
      peek: { peer: "b", focus: ["m1"], openAtFocus: true },
    });
    expect(restorePanels(kept, "a", everyone)).toEqual({ file: null, peek: { peer: "b", focus: [] } });
  });

  it("drops a side chat whose other bot is gone, and keeps the file beside it", () => {
    const kept = keepPanels(new Map(), "a", { file: files, peek: { peer: "gone", focus: [] } });
    expect(restorePanels(kept, "a", (id) => id !== "gone")).toEqual({ file: files, peek: null });
  });

  it("leaves the map it was given as it was", () => {
    const before: PanelsKept = new Map();
    keepPanels(before, "a", { file: files, peek: null });
    expect(before.size).toBe(0);
  });
});
