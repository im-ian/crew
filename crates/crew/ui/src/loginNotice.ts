import type { AgentInfo } from "./types";

/**
 * The CLIs that need a login in this list and did not in the last one: the
 * island says each once, for all its bots. `next` is the set to hand back as
 * `prev` for the following list.
 */
export function newlySignedOut(
  prev: ReadonlySet<string>,
  agents: readonly AgentInfo[],
): { fresh: string[]; next: Set<string> } {
  const next = new Set<string>();
  for (const a of agents) if (a.login) next.add(a.login);
  const fresh = [...next].filter((cli) => !prev.has(cli));
  return { fresh, next };
}
