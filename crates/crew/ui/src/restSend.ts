import type { Asleep } from "./types";

/** What the user chose when asked about a line for a sleeping bot. */
export type RestChoice = "later" | "now" | "cancel";

/** The question being asked: which bot, and how its limit stands. */
export type RestAsk = { agent: string; asleep: Asleep };

/**
 * Whether a line from the composer needs asking first: its bot sleeps. A
 * `crew tell` from another bot, a mention, and a routine do not come through
 * the composer, so they are never asked about.
 */
export function needsRestAsk(asleep: Asleep | null | undefined): asleep is Asleep {
  return !!asleep;
}
