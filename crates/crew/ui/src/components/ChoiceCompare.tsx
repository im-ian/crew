import { useLayoutEffect, useRef, useState, type CSSProperties } from "react";
import { useT } from "../LocaleContext";
import { Check } from "../icons";
import { optionView, shortLabels } from "../choiceView";
import type { ChoiceOption } from "../types";

/**
 * A question's options side by side: one card each, a row per thing they
 * are compared by. A press anywhere on a card picks it, as a row of the
 * list would. The row names stay at the left while the cards scroll under
 * them, one card at a time.
 */
export function ChoiceCompare({
  options,
  keys,
  cell,
  selected,
  disabled,
  multi,
  onToggle,
}: {
  options: ChoiceOption[];
  keys: string[];
  cell: (optionId: string, key: string) => string;
  selected: string[];
  disabled: boolean;
  multi: boolean;
  onToggle: (id: string) => void;
}) {
  const t = useT();
  // A multi pick has its own mark in the badge's place, so a short name
  // stays the title. The same rule as a row of the list.
  const short = !multi && shortLabels(options);
  const [hot, setHot] = useState<string | null>(null);
  const [focus, setFocus] = useState<string | null>(null);
  // The swipe hint shows only when the cards do not all fit.
  const wrap = useRef<HTMLDivElement>(null);
  const [over, setOver] = useState(false);
  const [keyWidth, setKeyWidth] = useState(0);
  useLayoutEffect(() => {
    const el = wrap.current;
    if (!el) return;
    const measure = () => {
      setOver(el.scrollWidth > el.clientWidth + 1);
      setKeyWidth(el.querySelector<HTMLElement>(".choice-cmp-key")?.offsetWidth || 0);
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(measure);
    watch.observe(el);
    return () => watch.disconnect();
  }, [options.length, keys.length]);
  const colClass = (id: string) =>
    (selected.includes(id) ? " is-on" : "") +
    (hot === id && !disabled ? " is-hot" : "") +
    (focus === id ? " is-focus" : "");
  const pick = (id: string) => {
    if (!disabled) onToggle(id);
  };
  return (
    <>
      <div
        className={"choice-cmp-wrap" + (disabled ? " is-off" : "")}
        ref={wrap}
        style={{ "--cmp-key": `${keyWidth}px` } as CSSProperties}
        onMouseLeave={() => setHot(null)}
      >
        <table className="choice-cmp">
          <thead>
            <tr>
              <th className="choice-cmp-key" aria-hidden="true" />
              {options.map((o, i) => {
                const view = optionView(o, i, short);
                const on = selected.includes(o.id);
                return (
                  <th key={o.id} className={"choice-cmp-col" + colClass(o.id)} onMouseEnter={() => setHot(o.id)}>
                    <button
                      type="button"
                      className="choice-cmp-head"
                      aria-pressed={on}
                      disabled={disabled}
                      onClick={() => pick(o.id)}
                      onFocus={(e) => {
                        if (e.currentTarget.matches(":focus-visible")) setFocus(o.id);
                      }}
                      onBlur={() => setFocus((cur) => (cur === o.id ? null : cur))}
                    >
                      <span className="choice-cmp-top">
                        {multi ? (
                          <span className="cmp-mark is-box" aria-hidden="true">
                            {on ? <Check size={13} /> : null}
                          </span>
                        ) : (
                          <>
                            <span className="choice-badge">{view.badge}</span>
                            <span className="cmp-mark" aria-hidden="true">
                              {on ? <Check size={13} /> : null}
                            </span>
                          </>
                        )}
                      </span>
                      {view.title ? <span className="choice-cmp-name">{view.title}</span> : null}
                      {view.sub ? <span className="choice-desc">{view.sub}</span> : null}
                      {o.recommended ? <span className="choice-rec is-alone">{t("thread.choiceRecommended")}</span> : null}
                    </button>
                  </th>
                );
              })}
            </tr>
          </thead>
          <tbody>
            {keys.map((k) => (
              <tr key={k}>
                <th className="choice-cmp-key" scope="row">
                  {k}
                </th>
                {options.map((o) => {
                  const v = cell(o.id, k);
                  return (
                    <td
                      key={o.id}
                      className={"choice-cmp-cell" + colClass(o.id) + (v ? "" : " is-none")}
                      onMouseEnter={() => setHot(o.id)}
                      onClick={() => pick(o.id)}
                    >
                      {v || "—"}
                    </td>
                  );
                })}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {over ? <p className="choice-cmp-swipe">{t("thread.choiceSwipe")}</p> : null}
    </>
  );
}
