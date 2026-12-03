import type { FileTabs } from "./fileRef";

/** A side chat beside a chat: the bot on the other end, and the run clicked. */
export type PeekState = {
  peer: string;
  focus: string[];
  openAtFocus?: boolean;
};

/** What stood beside a bot's chat when the user went to another one. */
export type KeptPanels = { file: FileTabs | null; peek: PeekState | null };

/**
 * The panel beside each bot's chat, kept while the user is in other chats and
 * given back when they return. Not stored: like the panel, it starts over
 * when the app opens again.
 */
export type PanelsKept = ReadonlyMap<string, KeptPanels>;

/**
 * The user leaves `bot`'s chat with `now` beside it. A file or side chat is
 * kept for it; with neither open (the user closed them), nothing is, so a
 * closed panel stays closed when they come back.
 */
export function keepPanels(kept: PanelsKept, bot: string, now: KeptPanels): PanelsKept {
  const next = new Map(kept);
  if (now.file || now.peek) next.set(bot, now);
  else next.delete(bot);
  return next;
}

/**
 * What to open beside `bot`'s chat. The side chat comes back at the bottom of
 * the other bot's chat, as a click on its note opens it, and only while that
 * bot still exists.
 */
export function restorePanels(
  kept: PanelsKept,
  bot: string | null | undefined,
  exists: (id: string) => boolean,
): KeptPanels {
  const had = bot ? kept.get(bot) : undefined;
  if (!had) return { file: null, peek: null };
  const peek = had.peek && exists(had.peek.peer) ? { peer: had.peek.peer, focus: [] } : null;
  return { file: had.file, peek };
}
