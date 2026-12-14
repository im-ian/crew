import { asleepOf } from "./rest";
import type { AgentInfo, ChatMessage } from "./types";

/** A window nobody sees asks this often: enough to show what changed the
 * moment it is back, which also asks at once. */
export const HIDDEN_POLL_MS = 5000;
/** The group layout changes only when someone edits it. */
export const GROUPS_SYNC_MS = 2000;

/**
 * The user's line is the last row and the bot is about to take it, so its
 * answer should show as it comes. Not for a bot that cannot take it now: one
 * that exited or sleeps until its limit ends, or a line waiting behind
 * another, whose bot is polled as working anyway.
 */
export function expectsAnswer(
  last: ChatMessage | undefined,
  agent: AgentInfo | null | undefined,
): boolean {
  if (!last || last.role !== "user" || last.queued) return false;
  if (!agent || agent.status === "exited" || asleepOf(agent)) return false;
  return true;
}

/** How often the open chat and the bot list are asked for. */
export function pollPace(hot: boolean, hidden: boolean): { msgMs: number; listMs: number } {
  if (hidden) return { msgMs: HIDDEN_POLL_MS, listMs: HIDDEN_POLL_MS };
  return hot ? { msgMs: 200, listMs: 200 } : { msgMs: 2000, listMs: 2000 };
}
