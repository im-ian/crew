/**
 * @vitest-environment happy-dom
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DRAG_THRESHOLD, followPress, pressWokeWindow, setFocusedAt, WAKE_MS, type PressHandlers } from "./press";

function ptr(type: string, x: number, y: number, over: PointerEventInit = {}) {
  return new PointerEvent(type, { pointerId: 1, clientX: x, clientY: y, buttons: 1, bubbles: true, cancelable: true, ...over });
}

function handlers() {
  const seen: string[] = [];
  const on: PressHandlers = {
    arm: () => seen.push("arm"),
    move: (ev) => seen.push(`move ${ev.clientX},${ev.clientY}`),
    drop: (_ev, armed) => seen.push(`drop ${armed}`),
    cancel: (armed) => seen.push(`cancel ${armed}`),
  };
  return { seen, on };
}

let stop: (() => void) | null = null;
afterEach(() => {
  stop?.();
  stop = null;
  vi.restoreAllMocks();
});

describe("pressWokeWindow", () => {
  beforeEach(() => setFocusedAt(Number.NEGATIVE_INFINITY));

  it("is the press of a window with no focus", () => {
    vi.spyOn(document, "hasFocus").mockReturnValue(false);
    expect(pressWokeWindow()).toBe(true);
  });

  it("is the press that came with the window coming to the front, and not one later", () => {
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
    expect(pressWokeWindow(document, 10_000)).toBe(false);
    setFocusedAt(10_000);
    expect(pressWokeWindow(document, 10_000 + 50)).toBe(true);
    expect(pressWokeWindow(document, 10_000 + WAKE_MS + 1)).toBe(false);
  });

  it("hears the window come to the front", () => {
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
    window.dispatchEvent(new Event("focus"));
    expect(pressWokeWindow()).toBe(true);
  });
});

describe("followPress", () => {
  it("stays a click under the threshold and becomes a drag past it", () => {
    const { seen, on } = handlers();
    stop = followPress({ pointerId: 1, x: 100, y: 100 }, on);
    window.dispatchEvent(ptr("pointermove", 100 + DRAG_THRESHOLD - 2, 101));
    expect(seen).toEqual([]);
    window.dispatchEvent(ptr("pointermove", 100, 100 + DRAG_THRESHOLD + 1));
    window.dispatchEvent(ptr("pointermove", 100, 130));
    window.dispatchEvent(ptr("pointerup", 100, 130, { buttons: 0 }));
    expect(seen).toEqual(["arm", `move 100,${100 + DRAG_THRESHOLD + 1}`, "move 100,130", "drop true"]);
  });

  it("is a click when the button comes up before the threshold", () => {
    const { seen, on } = handlers();
    stop = followPress({ pointerId: 1, x: 0, y: 0 }, on);
    window.dispatchEvent(ptr("pointermove", 2, 2));
    window.dispatchEvent(ptr("pointerup", 2, 2, { buttons: 0 }));
    expect(seen).toEqual(["drop false"]);
  });

  it("lets go when the pointer moves with no button down: the release went elsewhere", () => {
    const { seen, on } = handlers();
    stop = followPress({ pointerId: 1, x: 0, y: 0 }, on);
    // The first click on a window in the back: its release never comes, then the mouse just moves.
    window.dispatchEvent(ptr("pointermove", 80, 40, { buttons: 0 }));
    window.dispatchEvent(ptr("pointermove", 120, 60, { buttons: 1 }));
    window.dispatchEvent(ptr("pointerup", 120, 60, { buttons: 0 }));
    expect(seen).toEqual(["cancel false"]);
  });

  it("drops a drag already going without landing it when the button is found up", () => {
    const { seen, on } = handlers();
    stop = followPress({ pointerId: 1, x: 0, y: 0 }, on);
    window.dispatchEvent(ptr("pointermove", 0, 20));
    window.dispatchEvent(ptr("pointermove", 0, 40, { buttons: 0 }));
    expect(seen).toEqual(["arm", "move 0,20", "cancel true"]);
  });

  it.each([
    ["a cancelled press", () => window.dispatchEvent(ptr("pointercancel", 0, 20, { buttons: 0 }))],
    ["the window losing the focus", () => window.dispatchEvent(new Event("blur"))],
    ["Esc", () => window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", cancelable: true }))],
    [
      "the window going out of sight",
      () => {
        vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
        document.dispatchEvent(new Event("visibilitychange"));
      },
    ],
  ])("ends on %s, landing nothing", (_name, end) => {
    const { seen, on } = handlers();
    stop = followPress({ pointerId: 1, x: 0, y: 0 }, on);
    window.dispatchEvent(ptr("pointermove", 0, 20));
    end();
    window.dispatchEvent(ptr("pointermove", 0, 60));
    window.dispatchEvent(ptr("pointerup", 0, 60, { buttons: 0 }));
    expect(seen).toEqual(["arm", "move 0,20", "cancel true"]);
  });

  it("minds only its own pointer, and hears nothing once stopped", () => {
    const { seen, on } = handlers();
    stop = followPress({ pointerId: 1, x: 0, y: 0 }, on);
    window.dispatchEvent(ptr("pointermove", 0, 50, { pointerId: 2 }));
    window.dispatchEvent(ptr("pointerup", 0, 50, { pointerId: 2, buttons: 0 }));
    expect(seen).toEqual([]);
    stop();
    window.dispatchEvent(ptr("pointermove", 0, 50));
    window.dispatchEvent(new Event("blur"));
    expect(seen).toEqual([]);
  });
});
