import { createContext, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api } from "./api";
import type { AgentInfo } from "./types";

export type GoneName = { id: string; name: string };

const EMPTY: ReadonlyMap<string, string> = new Map();
const Ctx = createContext<ReadonlyMap<string, string>>(EMPTY);

/** Names of bots that are gone, from the chat that was kept. */
export function useGoneNames(): ReadonlyMap<string, string> {
  return useContext(Ctx);
}

/** The kept name for `id`, or nothing when it was never stored. */
export function goneDisplayName(gone: ReadonlyMap<string, string>, id: string): string | undefined {
  const direct = gone.get(id);
  if (direct) return direct;
  const lower = id.toLowerCase();
  for (const [key, name] of gone) {
    if (key.toLowerCase() === lower) return name;
  }
  return undefined;
}

/** A face the chip can draw. It is not on the roster, so nothing opens it. */
export function goneAgent(id: string, name: string): AgentInfo {
  return { id, name, status: "exited", cmd: [], cwd: "", routines: [] };
}

/**
 * Live bots stay as they are. A kept name is added only for an id the roster
 * no longer has, so `@id` can still be read as that name.
 */
export function withGoneNames(
  agents: readonly AgentInfo[],
  gone: ReadonlyMap<string, string>,
): readonly AgentInfo[] {
  if (gone.size === 0) return agents;
  const have = new Set(agents.map((a) => a.id.toLowerCase()));
  const extra: AgentInfo[] = [];
  for (const [id, name] of gone) {
    if (!id || !name || have.has(id.toLowerCase())) continue;
    extra.push(goneAgent(id, name));
  }
  return extra.length ? [...agents, ...extra] : agents;
}

function asMap(rows: unknown): Map<string, string> {
  const map = new Map<string, string>();
  if (!Array.isArray(rows)) return map;
  for (const row of rows) {
    if (!row || typeof row !== "object") continue;
    const id = String((row as GoneName).id ?? "").trim();
    const name = String((row as GoneName).name ?? "").trim();
    if (!id || !name || name.toLowerCase() === id.toLowerCase()) continue;
    map.set(id, name);
  }
  return map;
}

/**
 * `names` is for a test. The window loads them once, and again when a bot
 * leaves the roster, from the chats Crew kept.
 */
export function GoneNamesProvider({
  agents,
  names,
  children,
}: {
  agents?: readonly { id: string }[];
  names?: readonly GoneName[];
  children: ReactNode;
}) {
  const fixed = useMemo(() => (names ? asMap(names) : null), [names]);
  const [loaded, setLoaded] = useState<ReadonlyMap<string, string>>(EMPTY);
  const seen = useRef<Set<string>>(new Set());
  const started = useRef(false);
  const token = useRef(0);
  const watch = agents !== undefined;
  const ids = (agents ?? []).map((a) => a.id).join("\0");
  useEffect(() => {
    if (fixed || !watch) return;
    const now = new Set(ids ? ids.split("\0") : []);
    let lost = false;
    for (const id of seen.current) {
      if (!now.has(id)) lost = true;
    }
    const first = !started.current;
    seen.current = now;
    if (!first && !lost) return;
    started.current = true;
    const mine = ++token.current;
    void Promise.resolve()
      .then(() => api.archivedMentionNames())
      .then((rows) => {
        if (token.current === mine) setLoaded(asMap(rows));
      })
      .catch(() => {});
  }, [fixed, watch, ids]);
  return <Ctx.Provider value={fixed ?? loaded}>{children}</Ctx.Provider>;
}
