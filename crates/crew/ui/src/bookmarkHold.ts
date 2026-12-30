import type { AgentInfo } from "./types";

/** `a` with message `id` marked or not; `null` leaves it as it is. */
export function withMark(a: AgentInfo, id: string, on: boolean | null): AgentInfo {
  if (on === null || !!a.bookmarks?.includes(id) === on) return a;
  const rest = (a.bookmarks ?? []).filter((x) => x !== id);
  return { ...a, bookmarks: on ? [...rest, id] : rest };
}

type Held = { agent: string; id: string; on: boolean; saved: boolean; turn: number; done: number | null };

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
    press(agent: string, id: string, on: boolean) {
      const key = agent + "\n" + id;
      const turn = ++clock;
      // `saved` is what the daemon last said it holds.
      const entry = held.get(key) ?? { agent, id, on, saved: !on, turn, done: null };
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
        [...held.values()].reduce((bot, h) => (h.agent === bot.id ? withMark(bot, h.id, h.on) : bot), a),
      );
    },
  };
}
