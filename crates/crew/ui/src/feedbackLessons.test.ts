import { describe, expect, it } from "vitest";
import type { BotFeedback, FeedbackLesson } from "./api";
import { activeLessons, droppedLessons, isActive, markState, meter } from "./feedbackLessons";

const line = (o: Partial<FeedbackLesson>): FeedbackLesson => ({ id: "x", keep: false, text: "결론 먼저", count: 1, last: 0, ...o });

describe("where lessons stand", () => {
  it("reads a 👍 line from its third mark, a 👎, pinned or own line at once", () => {
    expect(isActive(line({ keep: true, count: 2 }))).toBe(false);
    expect(isActive(line({ keep: true, count: 3 }))).toBe(true);
    expect(isActive(line({ keep: true, count: 1, own: true }))).toBe(true);
    expect(isActive(line({ keep: true, count: 1, pinned: true }))).toBe(true);
    expect(isActive(line({ keep: false, count: 1 }))).toBe(true);
    expect(isActive(line({ keep: false, dropped: true }))).toBe(false);
  });

  it("orders pinned first, then by count, and measures the room", () => {
    const fb: BotFeedback = {
      marks: [],
      lessons: [line({ id: "a", count: 2 }), line({ id: "b", count: 5 }), line({ id: "c", pinned: true, text: "핀" }), line({ id: "d", dropped: true })],
    };
    expect(activeLessons(fb).map((l) => l.id)).toEqual(["c", "b", "a"]);
    expect(droppedLessons(fb).map((l) => l.id)).toEqual(["d"]);
    expect(meter(activeLessons(fb))).toEqual({ lines: 3, chars: 11, tokens: 4, pinnedChars: 1 });
  });

  it("says where each mark went", () => {
    const fb: BotFeedback = {
      marks: [],
      lessons: [line({ id: "a" }), line({ id: "w", keep: true, count: 2 }), line({ id: "d", dropped: true })],
    };
    const mark = (lesson?: string) => ({ id: "m", up: false, ts: 0, lesson });
    expect(markState(mark(), fb)).toEqual({ kind: "pending" });
    expect(markState(mark("a"), fb)).toEqual({ kind: "line", n: 1 });
    expect(markState(mark("w"), fb)).toEqual({ kind: "waiting", count: 2 });
    expect(markState(mark("d"), fb)).toEqual({ kind: "dropped" });
    expect(markState(mark("gone"), fb)).toEqual({ kind: "pending" });
  });
});
