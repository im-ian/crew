/** How close to the end still counts as reading the newest line. */
export const STICK_PX = 24;

/** What a scroll says about following the newest line. */
export type StickMove = "bottom" | "up" | null;

/**
 * Reaching the end turns following on. Only a move up turns it off.
 * A reflow moves the scroll too, and fires the same event: a narrower
 * window or a picture that loads leaves the thread short of its end before
 * it is put back. Reading that as the reader's own scroll stopped the thread
 * following until they scrolled down by hand.
 */
export function stickMove(lastTop: number | null, top: number, gap: number): StickMove {
  if (gap < STICK_PX) return "bottom";
  if (lastTop !== null && top < lastTop - 1) return "up";
  return null;
}

/**
 * Where a thread goes after the box around it was rebuilt. Splitting the chat
 * turns the halves from display: contents into grids, and WebKit drops the
 * thread's scroll to the top then. Read as a move up, that drop stopped the
 * thread following and left it at its first line. A thread that followed the
 * end goes back to it; any other goes back to `lastTop`, used when the line it
 * was on cannot be found (`placeScroll`).
 */
export function rebuiltTop(follow: boolean, lastTop: number | null, end: number): number | null {
  if (follow) return end;
  return lastTop;
}

/**
 * The line a reader is on: the first one still on screen, where its top is
 * from the thread's top, how tall it is, and how wide the thread was then.
 */
export type Place = { id: string; y: number; height: number; width: number };

export function readPlace(thread: HTMLElement): Place | null {
  const top = thread.getBoundingClientRect().top;
  for (const line of thread.querySelectorAll<HTMLElement>("[data-msg-id]")) {
    const box = line.getBoundingClientRect();
    if (box.bottom <= top + 1) continue;
    return { id: line.dataset.msgId!, y: box.top - top, height: box.height, width: thread.clientWidth };
  }
  return null;
}

/**
 * The scrollTop that puts that line back. A line cut by the top of the thread
 * keeps the share of it that had scrolled past, as its height changes with the
 * width. Null when the line is not on the page.
 */
export function placeScroll(thread: HTMLElement, place: Place): number | null {
  const line = thread.querySelector(`[data-msg-id="${CSS.escape(place.id)}"]`);
  if (!line) return null;
  const box = line.getBoundingClientRect();
  const y = place.y < 0 && place.height > 0 ? (place.y / place.height) * box.height : place.y;
  return thread.scrollTop + box.top - thread.getBoundingClientRect().top - y;
}
