import { groupLead, parseItemKey } from "./groups";
import type { TFn } from "./i18n";
import type { AgentInfo, Group } from "./types";
import { asleepLine, asleepOf, coveredLine, coveredOf } from "./rest";
import { showsWatch, watchLabel } from "./watchView";

/** Which colour a status word takes: `.head-status.is-<tone>`. */
export type StatusTone =
  | "working"
  | "watching"
  | "blocked"
  | "exited"
  | "waiting"
  | "idle"
  | "asleep"
  | "covered";

export type StatusView = { tone: StatusTone; text: string };

/**
 * What a bot is doing, as the chat header says it. Idle says nothing there.
 * A watch names what it watches; a teammate's bot with a question open is
 * waiting on its owner, not on this user.
 */
export function statusView(
  agent: AgentInfo | null | undefined,
  now: number,
  t: TFn,
): StatusView | null {
  if (!agent) return null;
  if (showsWatch(agent)) return { tone: "watching", text: watchLabel(agent, now, t) };
  return wordFor(agent, t);
}

/**
 * One short word for a row in a list: idle reads as such, and a watch drops
 * what it watches, which the bot's own header still shows.
 */
export function briefStatus(agent: AgentInfo, t: TFn): StatusView {
  if (showsWatch(agent)) return { tone: "watching", text: t("header.statusWatchingNew") };
  return wordFor(agent, t) ?? { tone: "idle", text: t("header.statusIdle") };
}

/**
 * The bots `agent` waits on, for the lists that name them (the header's
 * chips, the sidebar's, the quick switcher, the lead's pane): whatever it is
 * doing meanwhile. A user's message that sets it working does not end the
 * wait, and the chips used to vanish for that turn and come back after it.
 * An exited bot says nothing.
 */
export function waitingList(agent: AgentInfo | null | undefined): string[] {
  if (!agent || agent.status === "exited") return [];
  return agent.waiting_on ?? [];
}

/**
 * The bots `agent` waits on while it rests, for what only a resting bot
 * shows: the waiting face, and "기다리는 중" as its one status word. Working
 * and needs review say more about it then.
 */
export function restingOn(agent: AgentInfo | null | undefined): string[] {
  if (!agent || agent.status !== "idle") return [];
  return agent.waiting_on ?? [];
}

/**
 * "기다리는 중 4" beside a bot's other status word, when it is working or
 * needs review and still waits on bots. Null when it rests (the waiting word
 * is its status then) or waits on none.
 */
export function alsoWaiting(agent: AgentInfo | null | undefined, t: TFn): string | null {
  if (!agent || agent.status === "idle") return null;
  const n = waitingList(agent).length;
  if (!n) return null;
  return n > 1 ? `${t("header.statusWaiting")} ${n}` : t("header.statusWaiting");
}

/**
 * Local bots among `ids` with a question card open. A remote bot's card is
 * for its owner, so it does not count as waiting on this user.
 */
export function askingAmong(ids: readonly string[], agents: readonly AgentInfo[]): AgentInfo[] {
  const byId = new Map(agents.map((a) => [a.id, a]));
  const seen = new Set<string>();
  const out: AgentInfo[] = [];
  for (const id of ids) {
    if (seen.has(id)) continue;
    seen.add(id);
    const a = byId.get(id);
    if (a?.asking && !a.remote) out.push(a);
  }
  return out;
}

/**
 * The status line when a bot this one waits on is asking the user.
 * Null when none of them is. Several name the first and count the rest.
 */
export function waitingUserPhrase(
  asking: readonly Pick<AgentInfo, "id" | "name">[],
  t: TFn,
): string | null {
  if (!asking.length) return null;
  const name = asking[0].name || asking[0].id;
  if (asking.length === 1) return t("header.waitingUser", { name });
  return t("header.waitingUserMore", { name, n: asking.length - 1 });
}

/** Of `waitingList`, the bots whose turn for it failed. */
export function waitingFailed(agent: AgentInfo | null | undefined): string[] {
  const ids = waitingList(agent);
  return (agent?.waiting_failed ?? []).filter((id) => ids.includes(id));
}

export type FoldMark = {
  /** Attention wins over working, so the one dot is never both. */
  tone: "blocked" | "working";
  working: number;
  attention: number;
};

/**
 * The dot on a collapsed group that has no lead. Null when the group is
 * open, a lead is still shown, or nobody is working or waiting on the user.
 * Attention is a blocked bot (an approval waiting) or an open question card.
 */
export function collapsedGroupMark(
  group: Group,
  agents: readonly Pick<AgentInfo, "id" | "status" | "asking">[],
): FoldMark | null {
  if (!group.collapsed || groupLead(group)) return null;
  const byId = new Map(agents.map((a) => [a.id, a]));
  let working = 0;
  let attention = 0;
  const seen = new Set<string>();
  for (const key of group.items) {
    const parsed = parseItemKey(key);
    if (!parsed || seen.has(parsed.id)) continue;
    seen.add(parsed.id);
    const agent = byId.get(parsed.id);
    if (!agent) continue;
    if (agent.status === "blocked" || agent.asking) attention += 1;
    else if (agent.status === "working") working += 1;
  }
  if (!working && !attention) return null;
  return { tone: attention > 0 ? "blocked" : "working", working, attention };
}

/** The bots of `group` that exist, once each: its rows, folded or not. */
function groupBots<T extends Pick<AgentInfo, "id">>(group: Group, agents: readonly T[]): T[] {
  const byId = new Map(agents.map((a) => [a.id, a]));
  const seen = new Set<string>();
  const out: T[] = [];
  for (const key of group.items) {
    const parsed = parseItemKey(key);
    if (!parsed || seen.has(parsed.id)) continue;
    seen.add(parsed.id);
    const agent = byId.get(parsed.id);
    if (agent) out.push(agent);
  }
  return out;
}

/** How many bots the group's head says it holds. */
export function groupCount(group: Group, agents: readonly Pick<AgentInfo, "id">[]): number {
  return groupBots(group, agents).length;
}

/**
 * What a folded group's head says about the bots inside it, lead included:
 * how many work and how many wait for the user's answer (a question card or
 * an approval). Nothing else is counted. Null when the group is open or no
 * bot does either.
 */
export function groupSummary(
  group: Group,
  agents: readonly Pick<AgentInfo, "id" | "status" | "asking" | "remote">[],
): { working: number; attention: number } | null {
  if (!group.collapsed) return null;
  let working = 0;
  let attention = 0;
  for (const agent of groupBots(group, agents)) {
    // A teammate's bot asks its owner, not this user.
    if (!agent.remote && (agent.status === "blocked" || agent.asking)) attention += 1;
    else if (agent.status === "working") working += 1;
  }
  return working || attention ? { working, attention } : null;
}

function wordFor(agent: AgentInfo, t: TFn): StatusView | null {
  if (agent.remote && agent.asking) return { tone: "blocked", text: t("header.statusOwner") };
  if (agent.status === "working") return { tone: "working", text: t("header.statusWorking") };
  if (agent.status === "blocked") return { tone: "blocked", text: t("header.statusBlocked") };
  if (agent.status === "exited") return { tone: "exited", text: t("header.statusExited") };
  // Out of its plan. The line says which AI and when it ends, so an exited
  // bot, which says nothing of the kind, is not mistaken for one that sleeps.
  const asleep = asleepOf(agent);
  if (asleep) return { tone: "asleep", text: asleepLine(asleep, t) };
  const covered = coveredOf(agent);
  if (covered) return { tone: "covered", text: coveredLine(covered, t) };
  if (restingOn(agent).length) return { tone: "waiting", text: t("header.statusWaiting") };
  return null;
}
