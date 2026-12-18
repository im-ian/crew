import { pinchOpens } from "./imageZoom";

/**
 * Every small picture that opens the big view when pressed: a question card's
 * picture, an option's thumbnail, a kept answer photo, a picture in a chat
 * bubble or album, a quoted picture and a feedback thumbnail.
 */
export const PICTURE_OPENERS = [
  "button.choice-media",
  '.choice-thumb[role="img"]',
  "button.choice-answer-photo",
  'img[role="button"]',
  "button.reply-quote.is-picture:not(:disabled)",
  "button.feedback-pic-open",
].join(",");

function openerOf(target: EventTarget | null): HTMLElement | null {
  if (!(target instanceof Element)) return null;
  // The big view has its own pinch.
  if (target.closest(".img-preview")) return null;
  return target.closest<HTMLElement>(PICTURE_OPENERS);
}

/**
 * Two fingers spreading over a small picture open it big, where the pinch
 * goes on. Without this the phone zooms the whole page (or nothing) under
 * the card, and the picture stays small.
 */
export function watchPinchOpen(doc: Document = document): () => void {
  let held: { el: HTMLElement; dist: number; opened: boolean } | null = null;
  const dist = (list: TouchList) => Math.hypot(list[0].clientX - list[1].clientX, list[0].clientY - list[1].clientY);
  const onStart = (e: TouchEvent) => {
    if (e.touches.length !== 2) {
      // A third finger leaves the picture alone; a first one starts over.
      if (e.touches.length > 2) held = null;
      return;
    }
    const a = openerOf(e.touches[0].target);
    const b = openerOf(e.touches[1].target);
    if (!a || a !== b) {
      held = null;
      return;
    }
    if (e.cancelable) e.preventDefault();
    held = { el: a, dist: dist(e.touches), opened: false };
  };
  const onMove = (e: TouchEvent) => {
    if (!held || e.touches.length !== 2) return;
    if (e.cancelable) e.preventDefault();
    if (held.opened) return;
    if (pinchOpens(held.dist, dist(e.touches))) {
      held.opened = true;
      held.el.click();
    }
  };
  const onEnd = (e: TouchEvent) => {
    if (e.touches.length === 0) held = null;
  };
  doc.addEventListener("touchstart", onStart, { passive: false });
  doc.addEventListener("touchmove", onMove, { passive: false });
  doc.addEventListener("touchend", onEnd);
  doc.addEventListener("touchcancel", onEnd);
  return () => {
    doc.removeEventListener("touchstart", onStart);
    doc.removeEventListener("touchmove", onMove);
    doc.removeEventListener("touchend", onEnd);
    doc.removeEventListener("touchcancel", onEnd);
  };
}
