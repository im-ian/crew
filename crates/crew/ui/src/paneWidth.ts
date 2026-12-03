import { createContext, useContext } from "react";

/**
 * The width the user dragged the panel beside a bot's chat to, for each bot,
 * until they close that panel. Not stored: like the panel itself, it starts
 * over when the app opens again. A chat, a file and the group pane share one
 * width, since one panel is open beside a chat at a time.
 */
export type PaneWidths = Readonly<Record<string, number>>;

export function setPaneWidth(widths: PaneWidths, bot: string, px: number | null): PaneWidths {
  if (px == null || !Number.isFinite(px)) return dropPaneWidth(widths, bot);
  const w = Math.round(px);
  return widths[bot] === w ? widths : { ...widths, [bot]: w };
}

export function dropPaneWidth(widths: PaneWidths, bot: string): PaneWidths {
  if (!(bot in widths)) return widths;
  const { [bot]: _, ...rest } = widths;
  return rest;
}

/** What a panel beside one bot's chat reads and writes. */
export type PaneWidth = {
  /** The bot whose chat the panel sits beside. */
  bot: string;
  /** The width kept for that bot, or null for the default. */
  width: number | null;
  /** Keep a width (null: back to the default). */
  set: (px: number | null) => void;
};

/** Null where nothing keeps widths: the panel then only remembers while it stays open. */
export const PaneWidthContext = createContext<PaneWidth | null>(null);

export function usePaneWidth(): PaneWidth | null {
  return useContext(PaneWidthContext);
}
