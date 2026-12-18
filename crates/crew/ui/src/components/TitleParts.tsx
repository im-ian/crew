import { Fragment, useLayoutEffect, useRef } from "react";

/**
 * A title whose `·`-separated parts wrap as whole pieces: when the line is
 * full the break falls before a part, and a part that starts a line leaves
 * its leading `·` out, so no line opens with a lone dot. A part wider than the
 * line still wraps inside itself. The words are unchanged (textContent is the
 * title as given).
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
      els.forEach((el) => el.classList.remove("title-part-start"));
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
    ro.observe(root);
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
