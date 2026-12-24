import { useLayoutEffect, type RefObject } from "react";

/** A quote with less room than this for its words gives up the name for them. */
const WORDS_MIN = 50;

/**
 * Takes the names off a row of quotes (`data-bare`) when one of them would be
 * left with a few letters. All or none, so the row reads the same way across.
 */
export function fitNames(row: HTMLElement): void {
  // Measured with the names on, so they come back once there is room.
  row.removeAttribute("data-bare");
  const tight = [...row.querySelectorAll(".reply-quote-who:not(.is-kept)")].some((who) => {
    const words = who.parentElement?.querySelector(".reply-quote-text");
    return !!words && words.clientWidth < WORDS_MIN && words.scrollWidth > words.clientWidth;
  });
  if (tight) row.setAttribute("data-bare", "");
}

/** `what` names what the row holds: it is measured again when that changes, or the width does. */
export function useFitNames(ref: RefObject<HTMLElement | null>, what: string): void {
  useLayoutEffect(() => {
    const row = ref.current;
    if (!row) return;
    fitNames(row);
    if (typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(() => fitNames(row));
    // A balloon is as wide as what it holds, so it is the chat's width that tells.
    watch.observe(row.closest(".thread") ?? row);
    return () => watch.disconnect();
  }, [ref, what]);
}
