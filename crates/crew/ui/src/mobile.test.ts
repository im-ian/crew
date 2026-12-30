import { describe, expect, it } from "vitest";
import {
  KEYBOARD_PX,
  REPLY_PX,
  SWIPE_MAX,
  isLongPress,
  keyboardOpen,
  railDragOpen,
  railSettle,
  dragAxis,
  AXIS_PX,
  FLING_PX_MS,
  swipeIntent,
  swipeOffset,
} from "./mobile";

describe("rail drag", () => {
  it("picks a direction only once the finger has moved", () => {
    expect(dragAxis(AXIS_PX - 2, 1)).toBeNull();
    expect(dragAxis(30, 6)).toBe("x");
    expect(dragAxis(6, 30)).toBe("y");
  });

  it("follows the finger from shut or from open", () => {
    expect(railDragOpen("open", 150, 300)).toBe(0.5);
    expect(railDragOpen("open", 900, 300)).toBe(1);
    expect(railDragOpen("close", -75, 300)).toBe(0.75);
    expect(railDragOpen("close", 40, 300)).toBe(1);
  });

  it("finishes past half, or on a flick whichever way it went", () => {
    expect(railSettle(0.6, 0)).toBe(true);
    expect(railSettle(0.4, 0)).toBe(false);
    expect(railSettle(0.2, FLING_PX_MS)).toBe(true);
    expect(railSettle(0.9, -FLING_PX_MS)).toBe(false);
  });
});

describe("isLongPress", () => {
  it("tells a held finger from a right click", () => {
    const click = new Event("contextmenu");
    const held = Object.assign(new Event("contextmenu"), { crewLongPress: true });
    expect(isLongPress(click)).toBe(false);
    expect(isLongPress(held)).toBe(true);
  });
});

describe("keyboardOpen", () => {
  it("sees the keyboard when text is being typed and the screen is well short", () => {
    expect(keyboardOpen(500, 800, true)).toBe(true);
    expect(keyboardOpen(800 - KEYBOARD_PX, 800, true)).toBe(false);
  });

  it("does not take a short screen with nothing typed for a keyboard", () => {
    expect(keyboardOpen(500, 800, false)).toBe(false);
  });
});

describe("swipe to reply", () => {
  it("waits until the finger has moved", () => {
    expect(swipeIntent(-4, 3)).toBe("undecided");
  });

  it("takes a clearly sideways pull, either way, as a swipe", () => {
    expect(swipeIntent(-30, 10)).toBe("swipe");
    expect(swipeIntent(40, 2)).toBe("swipe");
  });

  it("leaves scrolling and a slanted pull to the page", () => {
    expect(swipeIntent(-12, 30)).toBe("scroll");
    expect(swipeIntent(-20, 15)).toBe("scroll");
  });

  it("follows the finger, then drags behind it, and stops at the most", () => {
    expect(swipeOffset(-30)).toBe(-30);
    expect(swipeOffset(-REPLY_PX)).toBe(-REPLY_PX);
    expect(swipeOffset(-REPLY_PX - 20)).toBeCloseTo(-(REPLY_PX + 7));
    expect(swipeOffset(-400)).toBe(-SWIPE_MAX);
    expect(swipeOffset(25)).toBe(25);
    expect(swipeOffset(400)).toBe(SWIPE_MAX);
  });
});
