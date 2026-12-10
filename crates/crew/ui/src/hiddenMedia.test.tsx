/**
 * @vitest-environment happy-dom
 */
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";

const mediaPaths = vi.fn(async (paths: string[]) =>
  paths.map((p) =>
    p.includes("/.ssh/") ? { reason: "sensitive" } : p.endsWith(".txt") ? { reason: "notMedia" } : { path: `/crew/uploads/hidden-media/${p.split("/").pop()}` },
  ),
);
vi.mock("./api", () => ({ api: { mediaPaths: (p: string[]) => mediaPaths(p) } }));

import {
  knownMedia,
  mediaAnswer,
  needsCopy,
  refusalKey,
  resetShownMedia,
  retryCopy,
  useShownMedia,
  type ShownMedia,
} from "./hiddenMedia";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

/** Mount `useShownMedia(path)` and read what it says now. */
function renderHook(path: string) {
  let seen: ShownMedia = { state: "direct" };
  function Probe() {
    seen = useShownMedia(path);
    return null;
  }
  const host = document.createElement("div");
  const root = createRoot(host);
  act(() => root.render(createElement(Probe)));
  return {
    current: () => seen,
    settle: async () => {
      await act(async () => {
        await Promise.resolve();
        await Promise.resolve();
        await new Promise((r) => setTimeout(r, 0));
      });
    },
    unmount: () => act(() => root.unmount()),
  };
}

afterEach(() => {
  resetShownMedia();
  mediaPaths.mockClear();
});

describe("needsCopy", () => {
  it("is a path with a hidden folder in it, as the window and the phone refuse it", () => {
    expect(needsCopy("/Users/me/proj/figma-size-layout/.claude/artifacts/shot.png")).toBe(true);
    expect(needsCopy("/Users/me/.grok/a.png")).toBe(true);
    expect(needsCopy("/Users/me/proj/shots/a.png")).toBe(false);
    expect(needsCopy("/Users/me/proj/./a.png")).toBe(false);
    expect(needsCopy("https://example.com/.well-known/a.png")).toBe(false);
    expect(needsCopy(null)).toBe(false);
  });
});

describe("mediaAnswer", () => {
  it("reads a copy, a reason, and anything else as the old hidden refusal", () => {
    expect(mediaAnswer({ path: "/c/a.png" })).toEqual({ path: "/c/a.png" });
    expect(mediaAnswer({ reason: "tooLarge" })).toEqual({ reason: "tooLarge" });
    expect(mediaAnswer({ reason: "sometime" })).toEqual({ reason: "hidden" });
    expect(mediaAnswer(undefined)).toEqual({ reason: "hidden" });
  });

  it("gives each reason its own note", () => {
    expect(refusalKey("sensitive")).toBe("file.sensitiveAt");
    expect(refusalKey("notMedia")).toBe("file.notMediaAt");
    expect(refusalKey("tooLarge")).toBe("file.tooLargeAt");
    expect(refusalKey("hidden")).toBe("file.hiddenAt");
    expect(refusalKey("missing")).toBe("file.missingAt");
  });
});

describe("useShownMedia", () => {
  it("asks once for an album's pictures and shows the copies", async () => {
    const a = "/tmp/d/.claude/a.png";
    const b = "/tmp/d/.claude/b.png";
    const key = "/tmp/d/.ssh/k.png";
    const hooks = [a, b, key, "/tmp/d/plain.png"].map((p) => renderHook(p));
    expect(hooks.map((h) => h.current().state)).toEqual(["pending", "pending", "pending", "direct"]);
    await hooks[0].settle();
    expect(mediaPaths).toHaveBeenCalledTimes(1);
    expect(mediaPaths).toHaveBeenCalledWith([a, b, key]);
    expect(hooks[0].current()).toEqual({ state: "copy", path: "/crew/uploads/hidden-media/a.png" });
    expect(hooks[2].current()).toEqual({ state: "refused", reason: "sensitive" });
    // Drawn again, nothing more is asked.
    renderHook(a);
    await hooks[0].settle();
    expect(mediaPaths).toHaveBeenCalledTimes(1);
    hooks.forEach((h) => h.unmount());
  });

  it("asks again once when a copy did not load, as after it was cleared", async () => {
    const a = "/tmp/d/.claude/a.png";
    const h = renderHook(a);
    await h.settle();
    expect(retryCopy(a)).toBe(true);
    expect(knownMedia(a).state).toBe("pending");
    await h.settle();
    expect(mediaPaths).toHaveBeenCalledTimes(2);
    expect(h.current().state).toBe("copy");
    expect(retryCopy(a)).toBe(false);
    h.unmount();
  });

  it("falls back to the hidden-folder note when the Mac cannot answer", async () => {
    mediaPaths.mockRejectedValueOnce(new Error("old daemon"));
    const h = renderHook("/tmp/d/.claude/x.png");
    await h.settle();
    expect(h.current()).toEqual({ state: "refused", reason: "hidden" });
    h.unmount();
  });
});
