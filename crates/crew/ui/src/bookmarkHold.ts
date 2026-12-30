import { decodePathPercents } from "./markdown";
import type { AgentInfo, BookmarkPart } from "./types";

/**
 * Whether two spellings are one picture. The daemon keeps a path as the message
 * writes it, and a rendered picture may hold it with escapes; it compares them
 * with the escapes undone, so the window does too.
 */
export function samePicture(a: string, b: string): boolean {
  return decodePathPercents(a) === decodePathPercents(b);
}

const samePart = (a: BookmarkPart, b: BookmarkPart) =>
  a.kind === "card" ? b.kind === "card" : b.kind === "image" && samePicture(a.path, b.path);

/** Whether `a` marks message `id`, or that part of it. */
export function isMarked(a: AgentInfo, id: string, part?: BookmarkPart): boolean {
  if (!part) return !!a.bookmarks?.includes(id);
  return !!a.bookmarked_parts?.some((m) => m.id === id && samePart(m.part, part));
}

/** One name for a message's words, or for one part of it. Both spellings of a picture's path give the same. */
export function markKey(id: string, part?: BookmarkPart): string {
  return JSON.stringify([id, part?.kind, part?.kind === "image" ? decodePathPercents(part.path) : null]);
}

/** `a` with message `id`, or that part of it, marked or not; `null` leaves it as it is. */
export function withMark(a: AgentInfo, id: string, on: boolean | null, part?: BookmarkPart): AgentInfo {
  if (on === null || isMarked(a, id, part) === on) return a;
  if (!part) {
    const rest = (a.bookmarks ?? []).filter((x) => x !== id);
    return { ...a, bookmarks: on ? [...rest, id] : rest };
  }
  const rest = (a.bookmarked_parts ?? []).filter((m) => m.id !== id || !samePart(m.part, part));
  return { ...a, bookmarked_parts: on ? [...rest, { id, part }] : rest };
}

type Held = {
  agent: string;
  id: string;
  part?: BookmarkPart;
  on: boolean;
  saved: boolean;
  turn: number;
  done: number | null;
};

/**
 * Keeps a bookmark press on screen until a bot list asked for after it was
 * saved arrives: one asked for before still has the old mark.
 */
export function holdMarks() {
  let clock = 0;
  const held = new Map<string, Held>();
  return {
    /** Call as a list is asked for; pass the answer to `apply`. */
    ask: () => ++clock,
    press(agent: string, id: string, on: boolean, part?: BookmarkPart) {
      const key = JSON.stringify([agent, markKey(id, part)]);
      const turn = ++clock;
      // `saved` is what the daemon last said it holds.
      const entry = held.get(key) ?? { agent, id, part, on, saved: !on, turn, done: null };
      Object.assign(entry, { on, turn, done: null });
      held.set(key, entry);
      return {
        kept() {
          entry.saved = on;
          if (entry.turn === turn) entry.done = ++clock;
        },
        /** What to show instead, or null when a later press decides. */
        refused() {
          if (entry.turn !== turn) return null;
          held.delete(key);
          return entry.saved;
        },
      };
    },
    apply(list: AgentInfo[], asked: number): AgentInfo[] {
      for (const [key, h] of held) {
        if (h.done !== null && asked > h.done) held.delete(key);
      }
      if (!held.size) return list;
      return list.map((a) =>
        [...held.values()].reduce((bot, h) => (h.agent === bot.id ? withMark(bot, h.id, h.on, h.part) : bot), a),
      );
    },
  };
}
