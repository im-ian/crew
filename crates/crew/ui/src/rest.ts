import type { TFn } from "./i18n";
import { cliLabel } from "./options";
import type { AgentInfo, Asleep, CliKind, Covered } from "./types";

/**
 * A bot whose CLI used up its plan. The daemon decides, and only for a bot
 * with no turn: one at work, asking, or exited shows what it is doing, and
 * one another AI covers keeps working.
 */
export function asleepOf(agent: AgentInfo | null | undefined): Asleep | null {
  if (!agent?.asleep || agent.remote || agent.status !== "idle") return null;
  return agent.asleep;
}

/** Out of its plan, but its next turn runs on another AI. */
export function coveredOf(agent: AgentInfo | null | undefined): Covered | null {
  if (!agent?.covered || agent.remote || agent.status !== "idle") return null;
  return agent.covered;
}

const pad = (n: number) => String(n).padStart(2, "0");

/** `15:00` today, `11/14 09:00` on another day: when a limit ends, as the daemon's notes say it. */
export function clockAt(unixSecs: number, now: Date = new Date()): string {
  const at = new Date(unixSecs * 1000);
  const hm = `${pad(at.getHours())}:${pad(at.getMinutes())}`;
  const today =
    at.getFullYear() === now.getFullYear() &&
    at.getMonth() === now.getMonth() &&
    at.getDate() === now.getDate();
  return today ? hm : `${at.getMonth() + 1}/${at.getDate()} ${hm}`;
}

/** The bot's own CLI as a line names it: `claude`, or `claude(API 키)` when it runs on a key. */
function ownAi(cli: string, key: string | undefined, t: TFn): string {
  return key ? t("rest.ownKey", { ai: cli }) : cli;
}

/** "잠듦 · grok 한도 · 15:00에 풀림", or, with no reset time, that it is checking. */
export function asleepLine(a: Asleep, t: TFn, now?: Date): string {
  return a.until
    ? t("rest.asleep", { ai: ownAi(a.cli, a.key, t), at: clockAt(a.until, now) })
    : t("rest.asleepUnknown", { ai: ownAi(a.cli, a.key, t) });
}

/**
 * "Grok 한도가 차서 Claude가 대신 답하고 있어요": the whole of it, for the
 * tooltips and screen readers. What shows is the badge on the face and the
 * logos in the header.
 */
export function coveredLine(c: Covered, t: TFn): string {
  const name = (cli: string) => cliLabel(cli as CliKind, t);
  return t(c.via_key ? "rest.coveredKey" : "rest.covered", {
    from: ownAi(name(c.from), c.from_key, t),
    to: name(c.to),
  });
}

/** The short tag a list row carries: when it wakes, or who stands in. */
export function restTag(agent: AgentInfo | null | undefined, t: TFn, now?: Date): string | null {
  const asleep = asleepOf(agent);
  if (asleep) {
    return asleep.until
      ? t("rest.tagUntil", { at: clockAt(asleep.until, now) })
      : t("rest.tagUnknown");
  }
  const covered = coveredOf(agent);
  if (!covered) return null;
  return t(covered.via_key ? "rest.tagCoveredKey" : "rest.tagCovered", { to: covered.to });
}

/** What the user is asked when they write to a sleeping bot. */
export function holdQuestion(a: Asleep, t: TFn, now?: Date): string {
  return a.until
    ? t("rest.hold.known", { ai: a.cli, at: clockAt(a.until, now) })
    : t("rest.hold.unknown", { ai: a.cli });
}

export type Woke = { cli: string; n: number };

/**
 * Bots that were asleep in the last list and are not now, grouped by the AI
 * whose limit ended. One that is gone, working, or now covered by another AI
 * did not wake because a limit was over, so it is not counted. Neither is
 * one that went to work: a line sent to it anyway started it. `next` is what
 * to hand back as `prev` for the following list.
 */
export function wokeBots(
  prev: ReadonlyMap<string, string>,
  agents: readonly AgentInfo[],
): { woke: Woke[]; next: Map<string, string> } {
  const next = new Map<string, string>();
  const byId = new Map(agents.map((a) => [a.id, a]));
  for (const a of agents) {
    const asleep = asleepOf(a);
    if (asleep) next.set(a.id, asleep.cli);
  }
  const counts = new Map<string, number>();
  for (const [id, cli] of prev) {
    if (next.has(id)) continue;
    const a = byId.get(id);
    if (!a || a.status !== "idle" || a.covered) continue;
    counts.set(cli, (counts.get(cli) ?? 0) + 1);
  }
  const woke = [...counts].map(([cli, n]) => ({ cli, n }));
  return { woke, next };
}
