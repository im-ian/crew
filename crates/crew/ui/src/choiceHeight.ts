import { useEffect, useLayoutEffect, useRef, type RefObject } from "react";

/** The same length as a step sliding in (`choice-turn-next`). */
const TURN_MS = 220;

/**
 * The steps of a question card share one box, and only the one in front takes
 * room. Turning to a step of another height would make the card jump, and the
 * bar under it with it; this slides the box from the old height to the new one.
 * `key` is what the card is showing. A turn caught half way goes on from where
 * the box was, and no motion is asked for with reduced motion.
 */
export function useStepHeight(box: RefObject<HTMLElement | null>, key: unknown) {
  const last = useRef<number | null>(null);
  const running = useRef<Animation | null>(null);

  // What the box measures from frame to frame, animation or not, is where a
  // turn starts from.
  useEffect(() => {
    const el = box.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => {
      last.current = el.getBoundingClientRect().height;
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, [box, key]);

  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const from = last.current;
    running.current?.cancel();
    running.current = null;
    el.style.overflow = "";
    const to = el.getBoundingClientRect().height;
    last.current = to;
    if (from === null || Math.abs(from - to) < 1 || typeof el.animate !== "function") return;
    if (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
    el.style.overflow = "hidden";
    const turn = el.animate([{ height: `${from}px` }, { height: `${to}px` }], {
      duration: TURN_MS,
      easing: "cubic-bezier(0.2, 0.7, 0.2, 1)",
    });
    running.current = turn;
    const done = () => {
      if (running.current !== turn) return;
      running.current = null;
      el.style.overflow = "";
    };
    turn.onfinish = done;
    turn.oncancel = done;
  }, [box, key]);
}
