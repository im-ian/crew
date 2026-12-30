import { useCallback, type RefObject } from "react";
import {
  keepsSideways,
  replyRow,
  startPull,
  swipeArmed,
  swipeBlocked,
  swipeIntent,
  type Pull,
} from "./swipeReply";

/**
 * Two fingers sliding sideways on a trackpad, over a balloon, answer it.
 *
 * A web page only hears `wheel`: nothing says when the fingers land or lift,
 * and the scroll coasts on after them. On macOS the app says it (scroll_phase.rs),
 * and `phasedSwipe` goes by that. Elsewhere `guessedSwipe` reads it from the
 * stream, and starts no reply when unsure.
 */

/** What the app says about the fingers. */
export type ScrollNotice = "begin" | "end" | "cancel" | "momentum-begin" | "momentum-end";

/** The window event those arrive as. */
export const SCROLL_PHASE_EVENT = "crew-scroll-phase";

export type WheelInput = {
  deltaX: number;
  deltaY: number;
  target: EventTarget | null;
  /** False for a pinch, Shift+wheel, a held button, a wheel counting lines. */
  plain: boolean;
  /** A tilt or notched wheel: a big even step no finger starts with. */
  notched: boolean;
  at: number;
};

/** The balloon under a gesture, to be pulled once the gesture is a swipe. */
export type SwipeSurface = (target: EventTarget | null) => (() => Pull) | null;

/** One gesture: it is a swipe or a scroll from the first clear move to its end. */
class Stroke {
  dx = 0;
  dy = 0;
  mode: "undecided" | "swipe" | "scroll";
  private pull: Pull | null = null;
  private readonly start: (() => Pull) | null;

  constructor(surface: SwipeSurface, target: EventTarget | null) {
    this.start = surface(target);
    this.mode = this.start ? "undecided" : "scroll";
  }

  /** The page moves against the fingers, so the balloon goes the other way of the deltas. */
  add(wheel: WheelInput) {
    if (this.mode === "scroll") return;
    this.dx -= wheel.deltaX;
    this.dy -= wheel.deltaY;
    if (this.mode === "undecided") this.mode = swipeIntent(this.dx, this.dy);
  }

  /** Whether this event must not scroll the page: a swipe holds it still. */
  claims(wheel: WheelInput): boolean {
    // A webview lets a gesture whose first event it did not hand over scroll
    // on by itself, so a clearly sideways one is claimed before it is decided.
    return this.mode === "swipe" || (this.mode === "undecided" && Math.abs(wheel.deltaX) > Math.abs(wheel.deltaY) * 1.5);
  }

  paint(dx = this.dx) {
    if (this.mode !== "swipe" || !this.start) return;
    this.pull ??= this.start();
    this.pull.move(dx);
    if (!this.pull.alive()) this.mode = "scroll";
  }

  finish(fire: boolean) {
    this.pull?.settle(fire);
    this.pull = null;
  }
}

export type WheelSwipe = {
  /** True when the event must not scroll the page. */
  wheel: (wheel: WheelInput) => boolean;
  notice: (notice: ScrollNotice) => void;
  /** The gesture is off: no reply, the balloon goes back. */
  cancel: () => void;
};

/** A wheel before its "begin": a mouse, if none comes within this long. */
export const BEGIN_WAIT_MS = 120;
/** After "end", for wheels still on their way. About two frames. */
export const LIFT_WAIT_MS = 50;
/** A lift never reported: the balloon does not stay out longer than this. */
export const STUCK_MS = 10_000;

/** macOS: the app says when the fingers land, lift and coast. */
export function phasedSwipe(surface: SwipeSurface): WheelSwipe {
  let stroke: Stroke | null = null;
  // "waiting": wheels came, "begin" has not. "lifting": "end" came.
  let state: "idle" | "waiting" | "fingers" | "lifting" = "idle";
  let coasting = false;
  let heldSwipe = false;
  let timer = 0;

  const after = (ms: number, run: () => void) => {
    window.clearTimeout(timer);
    timer = window.setTimeout(run, ms);
  };
  const end = (fire: boolean) => {
    window.clearTimeout(timer);
    if (stroke) {
      // Wheels no "begin" claimed say nothing about the last gesture.
      if (state !== "waiting") heldSwipe = stroke.mode === "swipe";
      stroke.finish(fire);
    }
    stroke = null;
    state = "idle";
  };

  return {
    wheel(wheel) {
      if (!wheel.plain) {
        end(false);
        return false;
      }
      // Coasting moves nothing; after a swipe it must not scroll the chat either.
      if (coasting) return heldSwipe;
      if (!stroke) {
        stroke = new Stroke(surface, wheel.target);
        if (state === "idle") {
          state = "waiting";
          after(BEGIN_WAIT_MS, () => end(false));
        }
      }
      stroke.add(wheel);
      if (state !== "waiting") stroke.paint();
      if (state === "fingers") after(STUCK_MS, () => end(false));
      return stroke.claims(wheel);
    },
    notice(notice) {
      if (notice === "begin") {
        // The last one lifted and a new one is here already.
        if (state === "lifting") end(true);
        else if (state !== "waiting") end(false);
        coasting = false;
        heldSwipe = false;
        state = "fingers";
        stroke?.paint();
        after(STUCK_MS, () => end(false));
      } else if (notice === "end") {
        if (state === "idle") return;
        state = "lifting";
        stroke?.paint();
        after(LIFT_WAIT_MS, () => end(true));
      } else if (notice === "momentum-begin") {
        // What coasts in from here on is not the fingers: decide now.
        if (state !== "idle") end(true);
        coasting = true;
      } else if (notice === "momentum-end") {
        coasting = false;
      } else {
        end(false);
      }
    },
    cancel() {
      end(false);
    },
  };
}

/** Wheels this far apart are two gestures; the same silence reads as a lift. */
export const IDLE_MS = 180;
/** A trackpad starts gently. A first step past this is a mouse wheel's. */
const FIRST_STEP_MAX = 40;
/** A swipe is at least this many events. */
const MIN_EVENTS = 4;
/** This many steps outward, each no bigger, down to `COAST_DROP`, is coasting. */
const COAST_STEPS = 6;
const COAST_DROP = 0.6;
const COAST_GAP_MS = 40;

/**
 * Without the app's word (Windows, a browser): a gesture is a run of wheels,
 * and it ends where they stop or plainly start to coast. A swipe that turns
 * up or down is dropped.
 */
export function guessedSwipe(surface: SwipeSurface): WheelSwipe {
  let stroke: Stroke | null = null;
  // Its reply is decided; the rest of the run moves nothing.
  let spent = false;
  let heldSwipe = false;
  let events = 0;
  let last = -Infinity;
  let step = 0;
  // Where the run of shrinking steps started: its first step and the pull then.
  let run = { steps: 0, first: 0, dx: 0 };
  let timer = 0;

  const decide = (fire: boolean) => {
    if (stroke) {
      heldSwipe = stroke.mode === "swipe";
      stroke.finish(fire && events >= MIN_EVENTS);
    }
    stroke = null;
    spent = true;
  };
  const rest = () => {
    decide(true);
    spent = false;
    heldSwipe = false;
    last = -Infinity;
  };

  return {
    wheel(wheel) {
      const gap = wheel.at - last;
      if (gap > IDLE_MS && last !== -Infinity) rest();
      last = wheel.at;
      window.clearTimeout(timer);
      timer = window.setTimeout(rest, IDLE_MS);
      if (!wheel.plain) {
        decide(false);
        heldSwipe = false;
        return false;
      }
      if (spent) return heldSwipe;
      if (!stroke) {
        stroke = new Stroke(surface, wheel.target);
        events = 0;
        step = 0;
        run = { steps: 0, first: 0, dx: 0 };
        if (wheel.notched || Math.abs(wheel.deltaX) > FIRST_STEP_MAX) stroke.mode = "scroll";
      }
      events += 1;
      const before = stroke.dx;
      stroke.add(wheel);
      if (stroke.mode !== "swipe") return stroke.claims(wheel);
      if (Math.abs(stroke.dy) > Math.max(12, Math.abs(stroke.dx) / 2)) {
        decide(false);
        heldSwipe = false;
        return false;
      }
      // Coasting only carries a pull further out, evenly, ever more slowly.
      const size = Math.abs(wheel.deltaX);
      const outward = -wheel.deltaX * before > 0;
      if (outward && step && size <= step && gap <= COAST_GAP_MS) {
        run.steps += 1;
      } else {
        run = { steps: 0, first: size, dx: stroke.dx };
      }
      step = size;
      if (run.steps >= COAST_STEPS && size <= run.first * COAST_DROP) {
        // Judged where the fingers left it, not where coasting took it.
        stroke.paint(run.dx);
        decide(swipeArmed(run.dx));
        return true;
      }
      stroke.paint();
      return true;
    },
    notice() {},
    cancel() {
      window.clearTimeout(timer);
      decide(false);
      spent = false;
      heldSwipe = false;
      last = -Infinity;
    },
  };
}

/** A tilt or notched mouse wheel reports whole notches. */
function notched(e: WheelEvent): boolean {
  const legacy = (e as WheelEvent & { wheelDeltaX?: number }).wheelDeltaX ?? 0;
  return legacy !== 0 && legacy % 120 === 0;
}

/** The wheels a swipe takes. A chat column stops these from scrolling it. */
const claimed = new WeakSet<Event>();
const hold = (e: Event) => {
  if (claimed.has(e)) e.preventDefault();
};

/**
 * A browser waits for the page before it scrolls wherever a listener may stop
 * the wheel. Only chat columns have one, so the rest of the app scrolls
 * without waiting. Every `.thread` takes this.
 */
export function swipeThread(thread: HTMLElement): () => void {
  thread.addEventListener("wheel", hold, { passive: false });
  return () => thread.removeEventListener("wheel", hold);
}

/** The ref of a chat column: keeps `ref` and holds its scroll for a swipe. */
export function useSwipeThread<T extends HTMLElement>(ref: RefObject<T | null>) {
  return useCallback(
    (thread: T | null) => {
      if (!thread) return;
      ref.current = thread;
      const off = swipeThread(thread);
      return () => {
        off();
        ref.current = null;
      };
    },
    [ref],
  );
}

/**
 * Swipe to reply from a trackpad. One listener hears every wheel, so a gesture
 * is judged from its first one wherever it starts, and stops none of them;
 * that is left to `swipeThread`. `phases`: the app reports the fingers (macOS).
 */
export function installWheelSwipe({ phases }: { phases: boolean }, doc: Document = document): () => void {
  const surface: SwipeSurface = (target) => {
    const hit = replyRow(target);
    if (!hit || !(target instanceof Element) || keepsSideways(target) || swipeBlocked(doc)) return null;
    return () => {
      const pull = startPull(hit, true);
      // A dialog or a selection that came up meanwhile keeps the reply from starting.
      return { ...pull, settle: (fire) => pull.settle(fire && !swipeBlocked(doc)) };
    };
  };
  const swipe = phases ? phasedSwipe(surface) : guessedSwipe(surface);
  // A held button: a text selection or a file being dragged.
  let pressed = false;
  // The scroll position a swipe holds, for an event that can no longer be stopped.
  let held: { thread: Element; top: number } | null = null;

  const onWheel = (e: WheelEvent) => {
    const claim = swipe.wheel({
      deltaX: e.deltaX,
      deltaY: e.deltaY,
      target: e.target,
      plain: !(e.ctrlKey || e.shiftKey || e.metaKey || e.altKey || e.buttons || pressed || e.deltaMode),
      notched: !phases && notched(e),
      at: e.timeStamp,
    });
    if (!claim) {
      held = null;
      return;
    }
    if (e.cancelable) claimed.add(e);
    else {
      const thread = e.target instanceof Element ? e.target.closest(".thread") : null;
      if (thread && held?.thread === thread) thread.scrollTop = held.top;
      else held = thread ? { thread, top: thread.scrollTop } : null;
    }
  };
  const onNotice = (e: Event) => swipe.notice((e as CustomEvent<ScrollNotice>).detail);
  const onDown = () => {
    pressed = true;
    swipe.cancel();
  };
  const onUp = () => {
    pressed = false;
  };
  const onGone = () => {
    pressed = false;
    swipe.cancel();
  };

  // Capture: ahead of the chat column's own listener.
  doc.addEventListener("wheel", onWheel, { capture: true, passive: true });
  window.addEventListener(SCROLL_PHASE_EVENT, onNotice);
  doc.addEventListener("pointerdown", onDown, true);
  doc.addEventListener("pointerup", onUp, true);
  doc.addEventListener("pointercancel", onUp, true);
  // A native menu or drag swallows the pointerup.
  doc.addEventListener("contextmenu", onUp, true);
  doc.addEventListener("dragend", onUp, true);
  window.addEventListener("blur", onGone);
  doc.addEventListener("visibilitychange", onGone);
  return () => {
    swipe.cancel();
    doc.removeEventListener("wheel", onWheel, true);
    window.removeEventListener(SCROLL_PHASE_EVENT, onNotice);
    doc.removeEventListener("pointerdown", onDown, true);
    doc.removeEventListener("pointerup", onUp, true);
    doc.removeEventListener("pointercancel", onUp, true);
    doc.removeEventListener("contextmenu", onUp, true);
    doc.removeEventListener("dragend", onUp, true);
    window.removeEventListener("blur", onGone);
    doc.removeEventListener("visibilitychange", onGone);
  };
}
