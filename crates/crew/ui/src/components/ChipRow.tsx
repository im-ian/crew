import { useLayoutEffect, useRef, type ReactNode } from "react";
import { useFitNames } from "../useFitNames";

/** How much of each end fades while there is more past it. The styles use the same. */
const FADE = 32;

/**
 * What goes with the message being written, on one line: its quotes, then its
 * files, pastes and pictures. On a computer the words give way first; past
 * that, and on a phone, the line moves sideways.
 */
export function ChipRow({
  ids,
  draft,
  children,
}: {
  /** One for each `data-chip` inside, in order. */
  ids: string[];
  /** Whose draft this is. Another one starts from its first chip. */
  draft: string;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const what = ids.join("\n");
  const seen = useRef({ ids, draft });
  useFitNames(ref, what);

  function shade() {
    const el = ref.current;
    if (!el) return;
    el.toggleAttribute("data-more-left", el.scrollLeft > 1);
    el.toggleAttribute("data-more-right", el.scrollLeft + el.clientWidth < el.scrollWidth - 1);
  }

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const was = seen.current;
    seen.current = { ids, draft };
    if (was.draft !== draft) el.scrollLeft = 0;
    else {
      // The one just added comes into view, wherever in the line it went.
      const at = ids.map((id) => !was.ids.includes(id)).lastIndexOf(true);
      const chip = at < 0 ? null : el.querySelectorAll("[data-chip]")[at];
      if (chip) {
        const box = el.getBoundingClientRect();
        const c = chip.getBoundingClientRect();
        const past = c.right + FADE - box.right;
        const before = c.left - FADE - box.left;
        if (past > 0) el.scrollLeft += Math.min(past, before);
        else if (before < 0) el.scrollLeft += before;
      }
    }
    shade();
  }, [what, draft]);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(shade);
    watch.observe(el);
    return () => watch.disconnect();
  }, []);

  return (
    <div
      ref={ref}
      className="chip-row"
      // Its own sideways drag, not the one that opens the drawer.
      data-no-rail-swipe
      onScroll={shade}
      onWheel={(e) => {
        // A plain mouse wheel has no sideways turn.
        if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) e.currentTarget.scrollLeft += e.deltaY;
      }}
    >
      {children}
    </div>
  );
}
