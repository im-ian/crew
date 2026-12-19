import { describe, expect, it } from "vitest";
import { isDoubleTap, pinchOpens, clampView, FIT, gesturePoint, MAX_SCALE, pinchView, pullKind, rubberView, turnedSize, wheelFactor, zoomAt, zoomKey } from "./imageZoom";

const picture = { width: 400, height: 300 };
const room = { width: 1000, height: 800 };

describe("turnedSize", () => {
  it("swaps the axes on a quarter turn and leaves a half turn alone", () => {
    const layout = { width: 400, height: 300 };
    expect(turnedSize(layout, 0)).toEqual(layout);
    expect(turnedSize(layout, 1)).toEqual({ width: 300, height: 400 });
    expect(turnedSize(layout, 2)).toEqual(layout);
    expect(turnedSize(layout, 3)).toEqual({ width: 300, height: 400 });
  });
});

describe("zoomAt", () => {
  it("keeps the point under the pointer still", () => {
    // 200px right of centre is 200px right of the picture's centre at 1x.
    const big = { width: 800, height: 600 };
    const view = zoomAt(FIT, 2, { x: 200, y: 0 }, big, room);
    expect(view.scale).toBe(2);
    // That spot is now 400px out from the picture's centre; it moves back by 200.
    expect(view.x).toBe(-200);
  });

  it("stops at the largest zoom and comes back to the fit", () => {
    expect(zoomAt(FIT, 100, { x: 0, y: 0 }, picture, room).scale).toBe(MAX_SCALE);
    expect(zoomAt({ scale: 2, x: 50, y: 20 }, 0.1, { x: 0, y: 0 }, picture, room)).toEqual(FIT);
  });
});

describe("clampView", () => {
  it("lets a zoomed picture move only until its edge meets the window", () => {
    // 4x is 1600 × 1200 in a 1000 × 800 window: 300 and 200 of slack each way.
    expect(clampView({ scale: 4, x: 999, y: -999 }, picture, room)).toEqual({ scale: 4, x: 300, y: -200 });
  });

  it("keeps a side that still fits centred", () => {
    expect(clampView({ scale: 2, x: 80, y: 40 }, picture, room)).toEqual({ scale: 2, x: 0, y: 0 });
  });
});

describe("wheelFactor", () => {
  it("zooms in on a pinch out and out on a pinch in", () => {
    expect(wheelFactor(-10)).toBeGreaterThan(1);
    expect(wheelFactor(10)).toBeLessThan(1);
    expect(wheelFactor(0)).toBe(1);
  });
});

describe("zoomKey", () => {
  it("reads + − 0 with or without ⌘", () => {
    expect(zoomKey({ key: "=", metaKey: true })).toBe("in");
    expect(zoomKey({ key: "+" })).toBe("in");
    expect(zoomKey({ key: "-", metaKey: true })).toBe("out");
    expect(zoomKey({ key: "0" })).toBe("fit");
    expect(zoomKey({ key: "ArrowLeft" })).toBeNull();
    expect(zoomKey({ key: "=", altKey: true })).toBeNull();
  });
});

describe("pinchView", () => {
  // Zoomed in twice, it is wider and taller than the room, so it can move.
  const picture = { width: 600, height: 500 };
  const room = { width: 800, height: 600 };

  it("follows the fingers' spread and keeps the picture's spot between them", () => {
    const start = { dist: 100, mid: { x: 50, y: 20 } };
    const v = pinchView(FIT, start, { dist: 200, mid: { x: 50, y: 20 } }, picture, room);
    expect(v.scale).toBe(2);
    // The spot at (50, 20) on the fitted picture is still at (50, 20).
    expect((50 - v.x) / v.scale).toBeCloseTo(50);
    expect((20 - v.y) / v.scale).toBeCloseTo(20);
  });

  it("moves the picture with both fingers", () => {
    const from = { scale: 2, x: 0, y: 0 };
    const start = { dist: 100, mid: { x: 0, y: 0 } };
    const v = pinchView(from, start, { dist: 100, mid: { x: 30, y: -10 } }, picture, room);
    expect(v).toEqual({ scale: 2, x: 30, y: -10 });
  });

  it("goes back to the fit when pinched in past it, and stops at the largest zoom", () => {
    const start = { dist: 200, mid: { x: 10, y: 10 } };
    expect(pinchView({ scale: 1.5, x: 5, y: 5 }, start, { dist: 50, mid: { x: 10, y: 10 } }, picture, room)).toEqual(FIT);
    expect(pinchView(FIT, { dist: 10, mid: { x: 0, y: 0 } }, { dist: 1000, mid: { x: 0, y: 0 } }, picture, room).scale).toBe(MAX_SCALE);
  });

  it("leaves the view alone when the fingers sit on one spot", () => {
    const from = { scale: 2, x: 10, y: 0 };
    expect(pinchView(from, { dist: 0, mid: { x: 0, y: 0 } }, { dist: 40, mid: { x: 0, y: 0 } }, picture, room)).toEqual(from);
  });
});

describe("gesturePoint", () => {
  it("uses the event's spot, or the fallback when a gesture event has none", () => {
    expect(gesturePoint({ clientX: 3, clientY: 4 }, { x: 0, y: 0 })).toEqual({ x: 3, y: 4 });
    expect(gesturePoint({}, { x: 7, y: 8 })).toEqual({ x: 7, y: 8 });
    expect(gesturePoint({ clientX: NaN, clientY: 4 }, { x: 7, y: 8 })).toEqual({ x: 7, y: 8 });
  });
});

describe("isDoubleTap", () => {
  it("takes two quick taps in one place", () => {
    expect(isDoubleTap({ t: 100, x: 10, y: 10 }, { t: 350, x: 14, y: 12 })).toBe(true);
  });
  it("leaves out a first tap, slow taps and far ones", () => {
    expect(isDoubleTap(null, { t: 350, x: 0, y: 0 })).toBe(false);
    expect(isDoubleTap({ t: 100, x: 10, y: 10 }, { t: 700, x: 10, y: 10 })).toBe(false);
    expect(isDoubleTap({ t: 100, x: 10, y: 10 }, { t: 200, x: 90, y: 10 })).toBe(false);
    expect(isDoubleTap({ t: 300, x: 10, y: 10 }, { t: 200, x: 10, y: 10 })).toBe(false);
  });
});

describe("pinchOpens", () => {
  it("waits for the fingers to spread, and ignores squeezing and bad numbers", () => {
    expect(pinchOpens(100, 105)).toBe(false);
    expect(pinchOpens(100, 120)).toBe(true);
    expect(pinchOpens(100, 60)).toBe(false);
    expect(pinchOpens(0, 120)).toBe(false);
    expect(pinchOpens(100, NaN)).toBe(false);
  });
});

describe("rubberView", () => {
  const picture = { width: 400, height: 300 };
  const room = { width: 400, height: 600 };
  it("follows the finger inside the limits", () => {
    expect(rubberView({ scale: 2, x: 100, y: 0 }, picture, room)).toEqual({ scale: 2, x: 100, y: 0 });
  });
  it("damps a pull past the edge and clamp lets it back", () => {
    const pulled = rubberView({ scale: 2, x: 300, y: 0 }, picture, room);
    expect(pulled.x).toBeGreaterThan(200);
    expect(pulled.x).toBeLessThan(300);
    expect(clampView(pulled, picture, room).x).toBe(200);
  });
  it("leaves a fitted picture where it is", () => {
    expect(rubberView({ scale: 1, x: 50, y: 50 }, picture, room)).toEqual(FIT);
  });
});

describe("pullKind", () => {
  it("is nothing until the finger has moved", () => expect(pullKind(3, 4)).toBeNull());
  it("reads a downward drag as a pull and a sideways one as a swipe", () => {
    expect(pullKind(2, 40)).toBe("pull");
    expect(pullKind(40, 5)).toBe("side");
    expect(pullKind(0, -40)).toBe("side");
  });
});
