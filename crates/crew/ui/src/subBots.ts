// Sub bots in the sidebar: each sits right under the bot that made it, when
// that bot is in the same group, and says when Crew clears it away.
import type { AgentInfo } from "./types";

/** Where a row sits among a maker's sub bots: under it, and the last one. */
export type Nest = "mid" | "last";

/**
 * A group's rows with each sub bot moved right under the bot that made it,
 * in the order the group keeps them. A sub bot whose maker is not among
 * `items` (moved to another group, gone, or filtered out) stays where it is
 * and is not nested. The group's lead (`lead`) is never nested, even when it
 * began as a sub bot; Crew keeps it first in the group's order.
 */
export function nestSubs<T extends { id: string; agent?: AgentInfo }>(
  items: readonly T[],
  lead?: string | null,
): { item: T; nest?: Nest }[] {
  const ids = new Set(items.map((i) => i.id));
  const makerOf = (i: T) => {
    if (lead && i.id === lead) return null;
    const by = i.agent?.sub?.made_by;
    return by && by !== i.id && ids.has(by) ? by : null;
  };
  // A maker that is itself nested would make a chain: Crew never makes one
  // (a sub bot makes no bots), and if a file says so it is drawn flat.
  const nested = (i: T) => {
    const by = makerOf(i);
    if (!by) return false;
    const maker = items.find((x) => x.id === by);
    return !!maker && !makerOf(maker);
  };
  const under = new Map<string, T[]>();
  for (const i of items) {
    if (!nested(i)) continue;
    const by = makerOf(i)!;
    under.set(by, [...(under.get(by) ?? []), i]);
  }
  const out: { item: T; nest?: Nest }[] = [];
  for (const i of items) {
    if (nested(i)) continue;
    out.push({ item: i });
    const kids = under.get(i.id) ?? [];
    kids.forEach((kid, n) => out.push({ item: kid, nest: n === kids.length - 1 ? "last" : "mid" }));
  }
  return out;
}

/**
 * Whole minutes until a resting sub bot is cleared away, rounded up; 0 when
 * it is under a minute (or already due). Null when nothing is set.
 */
export function minutesToClear(clearsAt: number | null | undefined, now: number): number | null {
  if (!clearsAt) return null;
  const left = clearsAt - now;
  if (left < 60_000) return 0;
  return Math.ceil(left / 60_000);
}
