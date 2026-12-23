// Keys on an open question card: a badge's letter (or its place as a
// number) picks, / goes to the typed answer, Enter goes on, Tab turns the
// stack. Read from `code`, so the keys work with a Korean layout on too.

export type CardKey =
  | { pick: number }
  | { other: true }
  | { enter: true }
  | { turn: 1 | -1 }
  | null;

export type CardKeyPlace = {
  /** The front question's option badges, in order. */
  badges: string[];
  /** The typed-answer row's badge, or null when it has none. */
  otherBadge: string | null;
  /** On the summary step, where nothing is picked. */
  summary: boolean;
  /** The card is a stack of questions. */
  stacked: boolean;
  step: number;
  /** Questions plus the summary. */
  total: number;
};

export function cardKey(
  e: { key: string; code: string; shiftKey?: boolean },
  at: CardKeyPlace,
): CardKey {
  if (e.key === "Enter" && !e.shiftKey) return { enter: true };
  if (e.key === "Tab") {
    if (!at.stacked) return null;
    const next = at.step + (e.shiftKey ? -1 : 1);
    // At either end Tab leaves the card the way the browser would.
    return next < 0 || next >= at.total ? null : { turn: e.shiftKey ? -1 : 1 };
  }
  if (at.summary) return null;
  if (e.key === "/" && at.otherBadge) return { other: true };
  const letter = /^Key([A-Z])$/.exec(e.code)?.[1];
  const digit = /^Digit([1-9])$/.exec(e.code)?.[1];
  const ch = letter ?? digit;
  if (!ch || e.shiftKey) return null;
  const byBadge = at.badges.findIndex((b) => b.toUpperCase() === ch);
  if (byBadge >= 0) return { pick: byBadge };
  if (at.otherBadge && at.otherBadge.toUpperCase() === ch) return { other: true };
  if (digit) {
    const i = Number(digit) - 1;
    if (i < at.badges.length) return { pick: i };
  }
  return null;
}

/** A sheet or a picker opened from a card, drawn on the page's body. */
export const CARD_LAYER = ".modal.open .bottom-sheet, .picker-layer";

const FOCUSABLE = "a[href], button, input, select, textarea, [tabindex], [contenteditable='true']";

/**
 * Tab inside `layer`: the focus goes from `from` (null: from outside) to the
 * next control that takes it, round from the last to the first. Done by hand
 * because the Mac app's WebKit passes over buttons with Tab, and so would
 * never get to a sheet's 완료. True when something took the focus.
 */
export function stepFocus(layer: HTMLElement, from: HTMLElement | null, back: boolean): boolean {
  const stops = [...layer.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => el.tabIndex >= 0);
  const at = from ? stops.indexOf(from) : -1;
  const first = at < 0 && back ? stops.length : at;
  for (let n = 1; n <= stops.length; n++) {
    const el = stops[(first + (back ? -n : n) + stops.length * 2) % stops.length];
    // One that is hidden or off does not take it: on to the next.
    el.focus();
    if (document.activeElement === el) return true;
  }
  return false;
}
