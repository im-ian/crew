import { itemKey } from "./groups";
import type { AgentInfo, Kind } from "./types";

const KEY = "crew.read";

export type ReadMap = Record<string, number>;

export function loadRead(): ReadMap {
  try {
    const raw = localStorage.getItem(KEY);
    if (!raw) return {};
    const v = JSON.parse(raw) as unknown;
    if (!v || typeof v !== "object") return {};
    const out: ReadMap = {};
    for (const [k, n] of Object.entries(v as Record<string, unknown>)) {
      if (typeof n === "number" && Number.isFinite(n) && n >= 0) out[k] = n;
    }
    return out;
  } catch {
    return {};
  }
}

export function saveRead(map: ReadMap) {
  try {
    localStorage.setItem(KEY, JSON.stringify(map));
  } catch {
    /* private mode / quota */
  }
}

/**
 * This device's cursors with the ones another device left in the daemon:
 * the later of the two for each chat. The same map when nothing moves.
 */
export function mergeRead(map: ReadMap, other: unknown): ReadMap {
  if (!other || typeof other !== "object") return map;
  let next = map;
  for (const [k, n] of Object.entries(other as Record<string, unknown>)) {
    if (typeof n !== "number" || !Number.isFinite(n) || n <= (next[k] ?? 0)) continue;
    if (next === map) next = { ...map };
    next[k] = n;
  }
  return next;
}

export function markRead(map: ReadMap, kind: Kind, id: string, ts: number): ReadMap {
  if (!id || ts <= 0) return map;
  const key = itemKey(kind, id);
  if ((map[key] ?? 0) >= ts) return map;
  return { ...map, [key]: ts };
}

export function isUnread(
  map: ReadMap,
  kind: Kind,
  id: string,
  lastTs: number,
  selectedKind: Kind | null,
  selectedId: string | null,
): boolean {
  if (!lastTs) return false;
  if (kind === selectedKind && id === selectedId) return false;
  return lastTs > (map[itemKey(kind, id)] ?? 0);
}

export function unreadKeys(
  map: ReadMap,
  agents: AgentInfo[],
  selectedKind: Kind | null,
  selectedId: string | null,
): string[] {
  const out: string[] = [];
  for (const a of agents) {
    if (isUnread(map, "agent", a.id, a.last_ts || 0, selectedKind, selectedId)) {
      out.push(itemKey("agent", a.id));
    }
  }
  return out;
}

/**
 * The first line written after the reader last looked, for a "new from here"
 * divider. Their own lines are not news to them. No cursor means the chat was
 * never read, and nothing is marked.
 */
export function firstUnreadId(
  rows: readonly { id: string; ts: number; mine: boolean }[],
  readAt: number,
): string | null {
  if (readAt <= 0) return null;
  return rows.find((r) => !r.mine && r.ts > readAt)?.id ?? null;
}

/**
 * Where the "새 메시지" divider goes. When every loaded line is newer than
 * the cursor and older rows are still unloaded, the boundary is above this
 * page: marking the first loaded line would pretend the reader had seen it.
 */
export function unreadDividerId(
  rows: readonly { id: string; ts: number; mine: boolean }[],
  readAt: number,
  older: number,
): string | null {
  if (readAt <= 0) return null;
  if (older > 0 && rows.every((r) => r.ts > readAt)) return null;
  return firstUnreadId(rows, readAt);
}

/** Away this long before the chat opened, and the way back offers a summary. */
export const CATCH_UP_MS = 30 * 60 * 1000;

/**
 * Where a summary of what was missed starts: the place the reader had got to
 * when the chat opened. Only when they were away for `CATCH_UP_MS` or more,
 * the bot wrote since, and they have not written to the bot since (a summary
 * asked for, or any other line, settles it). `null` means no button.
 */
export function catchUpFrom(
  rows: readonly { id: string; ts: number; mine: boolean }[],
  readAt: number,
  openedAt: number,
  /** The missed lines sit above the loaded page, so none of them is in `rows`. */
  boundaryAbove = false,
): number | null {
  if (readAt <= 0 || openedAt - readAt < CATCH_UP_MS) return null;
  if (rows.some((r) => r.mine && r.ts > readAt)) return null;
  if (!boundaryAbove && !firstUnreadId(rows, readAt)) return null;
  return readAt;
}
