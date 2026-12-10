import { describe, expect, it } from "vitest";
import { enterAction, enterHint } from "./composerEnter";

describe("enterAction", () => {
  it("sends on Enter, and ⌘Enter or Ctrl+Enter sends over a question", () => {
    expect(enterAction({ key: "Enter" })).toBe("send");
    expect(enterAction({ key: "Enter", metaKey: true })).toBe("send-anyway");
    expect(enterAction({ key: "Enter", ctrlKey: true })).toBe("send-anyway");
  });

  it("keeps ⌘⇧Enter as steer and ⇧Enter as a new line", () => {
    expect(enterAction({ key: "Enter", metaKey: true, shiftKey: true })).toBe("steer");
    expect(enterAction({ key: "Enter", ctrlKey: true, shiftKey: true })).toBe("steer");
    expect(enterAction({ key: "Enter", shiftKey: true })).toBe("line");
  });

  it("leaves other keys alone", () => {
    expect(enterAction({ key: "a", metaKey: true })).toBe(null);
  });
});

describe("enterAction on a phone", () => {
  it("leaves return to the editor, with or without ⇧, so only the button sends", () => {
    expect(enterAction({ key: "Enter" }, true)).toBe("native");
    expect(enterAction({ key: "Enter", shiftKey: true }, true)).toBe("native");
  });

  it("keeps ⌘Enter and ⌘⇧Enter for a keyboard plugged into it", () => {
    expect(enterAction({ key: "Enter", metaKey: true }, true)).toBe("send-anyway");
    expect(enterAction({ key: "Enter", ctrlKey: true, shiftKey: true }, true)).toBe("steer");
    expect(enterAction({ key: "a" }, true)).toBe(null);
  });

  it("labels the return key for what it does", () => {
    expect(enterHint(true)).toBe("enter");
    expect(enterHint(false)).toBe("send");
  });
});
