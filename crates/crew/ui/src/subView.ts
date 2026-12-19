import type { TFn } from "./i18n";
import type { AgentInfo, ChatMessage, SubAgent, SubState } from "./types";

/** The peer id a subagent's notes carry: `sub:<call id>:<type>`. */
export function subPeer(from: string): { id: string; kind: string } | null {
  const bare = from.startsWith("to:") ? from.slice(3) : from;
  if (!bare.startsWith("sub:")) return null;
  const rest = bare.slice(4);
  const cut = rest.indexOf(":");
  if (cut < 0) return { id: rest, kind: "" };
  return { id: rest.slice(0, cut), kind: rest.slice(cut + 1) };
}

/** A note between a bot and its own subagent, either way. */
export function isSubNote(m: ChatMessage): boolean {
  return m.role === "system" && (m.kind === "sent" || m.kind === "received") && subPeer(String(m.from || "")) !== null;
}

/** The subagents still running, by the bot's own list. */
export function runningIds(agent: AgentInfo | null | undefined): Set<string> {
  return new Set((agent?.subagents ?? []).filter((s) => s.state === "running").map((s) => s.id));
}

/**
 * The subagents of one thread line, in the order they were started. The record
 * is on the row that handed the work over; a chat an older Crew wrote has the
 * two notes only, so it reads as done with the report, or as stopped when no
 * report came. A subagent the row says is running but the bot no longer lists
 * is stopped, as it is after a restart.
 */
export function subEntries(msgs: readonly ChatMessage[], running: ReadonlySet<string>): SubAgent[] {
  const byId = new Map<string, SubAgent>();
  const order: string[] = [];
  for (const m of msgs) {
    const peer = subPeer(String(m.from || ""));
    if (!peer) continue;
    let entry = byId.get(peer.id);
    if (!entry) {
      entry = m.sub
        ? { ...m.sub }
        : { id: peer.id, kind: peer.kind, what: "", state: "running", since: m.ts, until: null, report: null };
      byId.set(peer.id, entry);
      order.push(peer.id);
    } else if (m.sub) {
      entry = { ...entry, ...m.sub };
      byId.set(peer.id, entry);
    }
    if (m.kind === "received" && m.text && !entry.report) {
      entry.report = m.text;
      if (!m.sub && entry.state === "running") entry.state = "done";
    }
  }
  return order.map((id) => {
    const entry = byId.get(id)!;
    return entry.state === "running" && !running.has(id) ? { ...entry, state: "stopped" } : entry;
  });
}

/** "12초", "3분", "1시간 5분". */
export function spanLabel(ms: number, t: TFn): string {
  const secs = Math.max(0, Math.round(ms / 1000));
  if (secs < 60) return t("sub.seconds", { n: secs });
  const mins = Math.floor(secs / 60);
  if (mins < 60) return t("sub.minutes", { n: mins });
  const hours = Math.floor(mins / 60);
  const rest = mins % 60;
  return rest ? t("sub.hoursMinutes", { h: hours, m: rest }) : t("sub.hours", { n: hours });
}

/** The time on a subagent's line: how long it has run, or how it ended and in how long. */
export function subTimeLabel(sub: SubAgent, now: number, t: TFn): string {
  if (sub.state === "running") return t("sub.running", { span: spanLabel(now - sub.since, t) });
  const took = spanLabel(Math.max(0, (sub.until ?? sub.since) - sub.since), t);
  if (sub.state === "failed") return t("sub.failed", { span: took });
  if (sub.state === "stopped") return t("sub.stopped", { span: took });
  return took;
}

export function subStateWord(state: SubState, t: TFn): string {
  const keys = {
    running: "sub.state.running",
    done: "sub.state.done",
    failed: "sub.state.failed",
    stopped: "sub.state.stopped",
  } as const;
  return t(keys[state]);
}

export type SubCounts = { subs: number; running: number; background: number };

/** What the header badge counts: every subagent of this stretch, those running, and the background tasks. */
export function subCounts(agent: AgentInfo | null | undefined): SubCounts {
  if (!agent || agent.remote) return { subs: 0, running: 0, background: 0 };
  const list = agent.subagents ?? [];
  return {
    subs: list.length,
    running: list.filter((s) => s.state === "running").length,
    background: agent.watch?.length ?? 0,
  };
}

/** The badge is there while something runs: a subagent or a background task. */
export function showsSubBadge(agent: AgentInfo | null | undefined): boolean {
  const c = subCounts(agent);
  return c.running > 0 || c.background > 0;
}
