import { Fragment, useLayoutEffect, useRef } from "react";

/**
 * A title whose `·`-separated parts wrap as whole pieces: when the line is
 * full the break falls before a part, and a part that starts a line leaves
 * its leading `·` out, so no line opens with a lone dot. A part wider than the
 * line, or a title that would run past two lines that way, falls back to plain
 * flowing text, which the two-line clamp can cut with an ellipsis and which
 * does not leave a short first part alone on its line. The words are
 * unchanged (textContent is the title as given).
 */
export function TitleParts({ text }: { text: string }) {
  const ref = useRef<HTMLSpanElement>(null);
  const parts = text.split(" · ");

  useLayoutEffect(() => {
    const root = ref.current;
    if (!root || parts.length < 2) return;
    const els = Array.from(root.querySelectorAll<HTMLElement>(".title-part"));
    function starts(el: HTMLElement, i: number) {
      return i > 0 && el.offsetTop > els[i - 1].offsetTop;
    }
    function measure() {
      root!.classList.remove("title-flow");
      els.forEach((el) => el.classList.remove("title-part-start"));
      const heights = els.map((el) => el.offsetHeight);
      const line = Math.min(...heights);
      const tops = new Set(els.map((el) => el.offsetTop));
      const wraps = line > 0 && heights.some((h) => h > line * 1.5);
      if (wraps || tops.size > 2) {
        root!.classList.add("title-flow");
        return;
      }
      const first = els.map(starts);
      first.forEach((s, i) => s && els[i].classList.add("title-part-start"));
      // Hiding a dot narrows its part; one that now fits on the line before
      // keeps its dot, so a dot is never missing mid-line.
      first.forEach((s, i) => {
        if (s && !starts(els[i], i)) els[i].classList.remove("title-part-start");
      });
    }
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    ro.observe(root.parentElement ?? root);
    return () => ro.disconnect();
  }, [text, parts.length]);

  return (
    <span ref={ref}>
      {parts.map((part, i) => (
        <Fragment key={i}>
          {i === 0 ? null : " "}
          <span className="title-part">
            {i === 0 ? null : <span className="title-dot">{"· "}</span>}
            {part}
          </span>
        </Fragment>
      ))}
    </span>
  );
}
