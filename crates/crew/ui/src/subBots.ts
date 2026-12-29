// Sub bots in the sidebar: each sits right under the bot that made it, when
// that bot is in the same group, and says when Crew clears it away.
import type { TFn } from "./i18n";
import type { AgentInfo } from "./types";

const MIN_MS = 60_000;
const HOUR_MS = 60 * MIN_MS;
const DAY_MS = 24 * HOUR_MS;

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

/** How a resting sub bot's clean-up line is said. Rounded up, never shorter than what is left. */
export type ClearSpan = { kind: "soon" } | { kind: "min" | "hour" | "day"; n: number };

/**
 * Days from a day left, hours from an hour left, otherwise minutes. Under a
 * minute is soon. Null when nothing is set.
 */
export function clearSpan(clearsAt: number | null | undefined, now: number): ClearSpan | null {
  if (!clearsAt) return null;
  const left = clearsAt - now;
  if (left >= DAY_MS) return { kind: "day", n: Math.ceil(left / DAY_MS) };
  if (left >= HOUR_MS) return { kind: "hour", n: Math.ceil(left / HOUR_MS) };
  if (left >= MIN_MS) return { kind: "min", n: Math.ceil(left / MIN_MS) };
  return { kind: "soon" };
}

/** The clean-up line for `span`. */
export function clearLineText(span: ClearSpan, t: TFn): string {
  if (span.kind === "soon") return t("sidebar.subClearsSoon");
  if (span.kind === "hour") return t("sidebar.subClearsHours", { n: span.n });
  if (span.kind === "day") return t("sidebar.subClearsDays", { n: span.n });
  return t("sidebar.subClears", { n: span.n });
}

/**
 * How long to wait before the line's bucket can change. Minutes stay on a
 * short tick. Hours and days sleep until the rounded count drops, and still
 * look again within six hours.
 */
export function clearTickMs(clearsAt: number, now: number): number {
  const left = clearsAt - now;
  if (left < HOUR_MS) return 15_000;
  const unit = left >= DAY_MS ? DAY_MS : HOUR_MS;
  const n = Math.ceil(left / unit);
  const until = left - (n - 1) * unit + 1_000;
  return Math.min(Math.max(until, 15_000), 6 * HOUR_MS);
}
