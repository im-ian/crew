/**
 * A press that may become a drag: the rail's rows, folders and routers, and
 * the grips in the AI and template lists.
 *
 * The press that brings the window to the front (the first click while the
 * app is in the back) is a click and never a drag: macOS hands that press to
 * the page but can keep its release, and a drag left waiting for it followed
 * the pointer with no button held. Any drag also ends, without landing, when
 * the button turns out to be up, the press is cancelled, or the window loses
 * the focus or goes out of sight.
 */

/** How far, in px, the pointer moves before a press becomes a drag. */
export const DRAG_THRESHOLD = 6;

/** How soon after the window comes to the front a press is still the one that brought it. */
export const WAKE_MS = 400;

let focusedAt = Number.NEGATIVE_INFINITY;
if (typeof window !== "undefined") {
  // On the window itself: the focus of an element inside does not reach here.
  window.addEventListener("focus", () => {
    focusedAt = performance.now();
  });
}

/**
 * Whether a press now is the one that brought the window to the front: the
 * page has no focus yet, or got it a moment ago.
 */
export function pressWokeWindow(doc: Document = document, now: number = performance.now()): boolean {
  return !doc.hasFocus() || now - focusedAt < WAKE_MS;
}

/** For tests: when the window last came to the front. */
export function setFocusedAt(at: number) {
  focusedAt = at;
}

export type PressHandlers = {
  /** The pointer went past the threshold: from here on it is a drag. */
  arm(ev: PointerEvent): void;
  /** Each move once a drag. */
  move(ev: PointerEvent): void;
  /** The button came up where the pointer is. `armed` says whether it was a drag. */
  drop(ev: PointerEvent, armed: boolean): void;
  /** It ended without landing. `armed` says whether it was a drag. */
  cancel(armed: boolean): void;
};

/**
 * Follows the press of `pointerId` that began at (`x`, `y`) until it comes up
 * or is given up. Returns a stop that drops the listeners without a word.
 */
export function followPress(
  start: { pointerId: number; x: number; y: number },
  on: PressHandlers,
  win: Window = window,
): () => void {
  let armed = false;
  let done = false;

  const finish = () => {
    if (done) return;
    done = true;
    win.removeEventListener("pointermove", onMove);
    win.removeEventListener("pointerup", onUp);
    win.removeEventListener("pointercancel", onCancel);
    win.removeEventListener("keydown", onKey);
    win.removeEventListener("blur", onGone);
    win.document.removeEventListener("visibilitychange", onHidden);
  };
  const give = () => {
    const was = armed;
    finish();
    on.cancel(was);
  };

  function onMove(ev: PointerEvent) {
    if (ev.pointerId !== start.pointerId) return;
    // No button down: its release went somewhere else. Nothing lands.
    if ((ev.buttons & 1) === 0) {
      give();
      return;
    }
    if (!armed) {
      if (Math.hypot(ev.clientX - start.x, ev.clientY - start.y) < DRAG_THRESHOLD) return;
      armed = true;
      on.arm(ev);
    }
    on.move(ev);
  }
  function onUp(ev: PointerEvent) {
    if (ev.pointerId !== start.pointerId) return;
    const was = armed;
    finish();
    on.drop(ev, was);
  }
  function onCancel(ev: PointerEvent) {
    if (ev.pointerId !== start.pointerId) return;
    give();
  }
  function onKey(ev: KeyboardEvent) {
    if (ev.key !== "Escape") return;
    ev.preventDefault();
    give();
  }
  function onGone() {
    give();
  }
  function onHidden() {
    if (win.document.visibilityState === "hidden") give();
  }

  win.addEventListener("pointermove", onMove);
  win.addEventListener("pointerup", onUp);
  win.addEventListener("pointercancel", onCancel);
  win.addEventListener("keydown", onKey);
  win.addEventListener("blur", onGone);
  win.document.addEventListener("visibilitychange", onHidden);
  return finish;
}
