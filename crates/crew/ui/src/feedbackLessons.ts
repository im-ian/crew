// How the 피드백 tab reads a bot's lessons. The daemon keeps the rules
// (feedback.rs: at most 8 lines of 80 characters, a 👍 line counts from its
// third mark, overflow merged then dropped); this only shows where each line
// and each mark stands.
import type { BotFeedback, FeedbackLesson, FeedbackMark } from "./api";

/** Lines the bot reads at most. */
export const MAX_LINES = 8;
/** Characters a line may hold. */
export const LINE_MAX = 80;
/** Lines the user may pin. */
export const MAX_PINS = 3;
/** Marks a 👍 line needs before the bot reads it. */
export const KEEP_AFTER = 3;

/** Whether the bot reads this line now. */
export function isActive(l: FeedbackLesson): boolean {
  if (l.dropped) return false;
  return !!l.own || !!l.pinned || !l.keep || l.count >= KEEP_AFTER;
}

/** A 👍 line still gathering marks. */
export function isWaiting(l: FeedbackLesson): boolean {
  return !l.dropped && !isActive(l);
}

/** The lines the bot reads, pinned first, then by how often they came up. */
export function activeLessons(fb: BotFeedback): FeedbackLesson[] {
  return (fb.lessons ?? [])
    .filter(isActive)
    .sort((a, b) => Number(!!b.pinned) - Number(!!a.pinned) || b.count - a.count || b.last - a.last);
}

export function droppedLessons(fb: BotFeedback): FeedbackLesson[] {
  return (fb.lessons ?? []).filter((l) => l.dropped).sort((a, b) => b.last - a.last);
}

export type Meter = { lines: number; chars: number; tokens: number; pinnedChars: number };

/** How much of the room the bot reads is used. */
export function meter(lines: FeedbackLesson[]): Meter {
  const len = (l: FeedbackLesson) => [...l.text].length;
  const chars = lines.reduce((n, l) => n + len(l), 0);
  const pinnedChars = lines.filter((l) => l.pinned).reduce((n, l) => n + len(l), 0);
  // About 2.6 characters a token across Korean and English.
  return { lines: lines.length, chars, tokens: Math.round(chars / 2.6), pinnedChars };
}

/** Where a mark went. */
export type MarkState =
  | { kind: "pending" }
  | { kind: "line"; n: number }
  | { kind: "waiting"; count: number }
  | { kind: "dropped" };

/**
 * Null when there is nothing to say: no line, and none is coming. A bot on
 * another PC (`remote`) never gets one, since it reads nothing kept here.
 */
export function markState(mark: FeedbackMark, fb: BotFeedback, remote = false): MarkState | null {
  const lesson = mark.lesson ? (fb.lessons ?? []).find((l) => l.id === mark.lesson) : undefined;
  const none: MarkState | null = mark.asked || remote ? null : { kind: "pending" };
  if (!lesson) return none;
  if (lesson.dropped) return { kind: "dropped" };
  if (isWaiting(lesson)) return { kind: "waiting", count: lesson.count };
  const n = activeLessons(fb).findIndex((l) => l.id === lesson.id);
  return n < 0 ? none : { kind: "line", n: n + 1 };
}
