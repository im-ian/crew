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

/** The strip while the keyboard is up, with the gap above it. */
export const COMPACT_STRIP = 66;
/** The list is worth keeping if this much of it shows: about a row and a half. */
export const LIST_ROOM = 96;

/**
 * Whether the small strip leaves the list room in a sheet at most `max` tall,
 * whose other parts take `fixed`. Without this a short phone with its keyboard
 * up showed no rows at all.
 */
export function stripFits(max: number, fixed: number): boolean {
  if (!(max > 0)) return true;
  return max - fixed - COMPACT_STRIP >= LIST_ROOM;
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
 * False while the phone's keyboard leaves no room for the strip, so it is put
 * away; true again when the keyboard goes. Looked at again when the screen's
 * height changes and when `again` changes (the search adds or takes a line).
 */
export function useStripRoom(watching: boolean, list: RefObject<HTMLElement | null>, again: string): boolean {
  const [fits, setFits] = useState(true);
  useLayoutEffect(() => {
    if (!watching) {
      setFits(true);
      return;
    }
    const look = () => {
      const el = list.current;
      const sheet = el?.closest<HTMLElement>(".dialog");
      if (!el || !sheet) return;
      setFits(stripFits(px(getComputedStyle(sheet).maxHeight), fixedHeight(sheet, el)));
    };
    look();
    window.visualViewport?.addEventListener("resize", look);
    window.addEventListener("resize", look);
    return () => {
      window.visualViewport?.removeEventListener("resize", look);
      window.removeEventListener("resize", look);
    };
  }, [watching, list, again]);
  return fits;
}
