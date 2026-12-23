import { useLayoutEffect, useState, useSyncExternalStore, type RefObject } from "react";
import { isWide } from "./askImages";
import type { ChoiceImage } from "./types";

/**
 * How a question's pictures sit in its choice sheet. The sheet covers the card
 * that shows them, so it shows them itself: a row above the search on a phone
 * and in a window with no room beside, one large picture beside the list in a
 * wide window, and a single wide picture across the top of a wider sheet.
 */
export type PictureLayout = "strip" | "side" | "wide";

/** The narrowest window the 920px sheet fits in with its 20px margins. */
export const SIDE_QUERY = "(min-width: 960px)";

export function pictureLayout(images: ChoiceImage[], phone: boolean, roomy: boolean): PictureLayout {
  if (phone) return "strip";
  if (images.length === 1 && isWide(images[0])) return "wide";
  return roomy ? "side" : "strip";
}

function subscribe(query: string) {
  return (cb: () => void) => {
    const q = window.matchMedia?.(query);
    q?.addEventListener("change", cb);
    return () => q?.removeEventListener("change", cb);
  };
}

const roomySubscribe = subscribe(SIDE_QUERY);

/** Whether the window has room for pictures beside the list. */
export function useRoomy(): boolean {
  return useSyncExternalStore(
    roomySubscribe,
    () => window.matchMedia?.(SIDE_QUERY).matches ?? false,
    () => false,
  );
}

/** Whether the phone's keyboard is up: `mobile.ts` marks the root then. */
export function useKeyboardUp(): boolean {
  return useSyncExternalStore(
    (cb) => {
      const watch = new MutationObserver(cb);
      watch.observe(document.documentElement, { attributes: true, attributeFilter: ["class"] });
      return () => watch.disconnect();
    },
    () => document.documentElement.classList.contains("kb-open"),
    () => false,
  );
}

/** The strip, and the small one, each with the gap above it. */
export const FULL_STRIP = 122;
export const COMPACT_STRIP = 66;
/** The list is worth keeping if this much of it shows: about a row and a half. */
export const LIST_ROOM = 96;

export type StripSize = "full" | "compact" | "hidden";

/**
 * How big the strip may be, given `room`, the height the list and the strip
 * share (null where it cannot be told): whole, small, or put away so the list
 * keeps a row and a half. The keyboard gets the small one at most. A phone on
 * its side and a short phone with its keyboard up showed no rows at all.
 */
export function stripSize(room: number | null, keyboard: boolean): StripSize {
  if (room === null) return keyboard ? "compact" : "full";
  if (!keyboard && room - FULL_STRIP >= LIST_ROOM) return "full";
  return room - COMPACT_STRIP >= LIST_ROOM ? "compact" : "hidden";
}

const px = (value: string) => parseFloat(value) || 0;

/** The height the sheet's parts other than the list and the pictures take. */
function fixedHeight(sheet: HTMLElement, list: HTMLElement): number {
  const style = getComputedStyle(sheet);
  let total = px(style.paddingTop) + px(style.paddingBottom) + px(getComputedStyle(list).marginTop);
  for (const part of Array.from(sheet.children) as HTMLElement[]) {
    if (part === list || part.classList.contains("sheet-pictures")) continue;
    const s = getComputedStyle(part);
    total += part.offsetHeight + px(s.marginTop) + px(s.marginBottom);
  }
  return total;
}

/**
 * The height the list and the strip share in the sheet, or null when the sheet
 * has no height limit to go by. Looked at again when the screen or the sheet
 * changes size and when `again` changes (the search adds or takes a line).
 * It does not count the strip, so putting the strip away cannot change it.
 */
export function useStripRoom(watching: boolean, list: RefObject<HTMLElement | null>, again: string): number | null {
  const [room, setRoom] = useState<number | null>(null);
  useLayoutEffect(() => {
    if (!watching) {
      setRoom(null);
      return;
    }
    const sheet = list.current?.closest<HTMLElement>(".dialog");
    if (!sheet) return;
    const look = () => {
      const el = list.current;
      if (!el) return;
      const max = px(getComputedStyle(sheet).maxHeight);
      setRoom(max > 0 ? max - fixedHeight(sheet, el) : null);
    };
    look();
    window.visualViewport?.addEventListener("resize", look);
    window.addEventListener("resize", look);
    // The sheet follows the visible screen a moment after the window says so.
    const sized = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(look);
    sized?.observe(sheet);
    return () => {
      window.visualViewport?.removeEventListener("resize", look);
      window.removeEventListener("resize", look);
      sized?.disconnect();
    };
  }, [watching, list, again]);
  return room;
}
