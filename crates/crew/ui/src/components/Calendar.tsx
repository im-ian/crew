import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { addDays, dayOf, isoDay, monthTitle, nights, readShortDay, speakDay, today, weekdays } from "../answerKinds";
import { ChevronLeft, ChevronRight } from "../icons";
import { useLocale, useT } from "../LocaleContext";

type Pick = { day: string } | { a: string; b: string; done: boolean };

/**
 * A month of days, Sunday first. One day, or a range on the same grid: the
 * first press is the start, the second the end, the days between tinted.
 * Days outside `min`..`max` are dimmed and cannot be picked. Arrows move a
 * day or a week, PageUp/PageDown a month, Home/End to the week's ends, Enter
 * picks.
 */
export function Calendar({
  value = "",
  a = "",
  b = "",
  range = false,
  min,
  max,
  onPick,
}: {
  value?: string;
  a?: string;
  b?: string;
  range?: boolean;
  min?: string | null;
  max?: string | null;
  onPick: (p: Pick) => void;
}) {
  const t = useT();
  const { locale } = useLocale();
  const now = today();
  const start = range ? a || value : value;
  const [focus, setFocus] = useState(() => dayOf(start || clampDay(now, min, max)));
  const [view, setView] = useState(() => new Date(focus.getFullYear(), focus.getMonth(), 1));
  const [sel, setSel] = useState({ day: value, a, b });
  const [hover, setHover] = useState("");
  const [keyed, setKeyed] = useState(false);
  const grid = useRef<HTMLDivElement | null>(null);

  const out = (s: string) => (!!min && s < min) || (!!max && s > max);

  useEffect(() => {
    if (keyed) grid.current?.querySelector<HTMLButtonElement>(".cal-day.is-focus")?.focus({ preventScroll: true });
  }, [focus, keyed]);
  // The grid takes the keys from the start, on the picked day or today.
  useEffect(() => {
    grid.current?.querySelector<HTMLButtonElement>(".cal-day.is-focus")?.focus({ preventScroll: true });
  }, []);

  function moveTo(d: Date) {
    setFocus(d);
    setView(new Date(d.getFullYear(), d.getMonth(), 1));
    if (range && sel.a && !sel.b) setHover(isoDay(d));
  }

  function pick(s: string) {
    if (out(s)) return;
    if (!range) {
      setSel({ day: s, a: "", b: "" });
      onPick({ day: s });
      return;
    }
    if (!sel.a || sel.b || s < sel.a) {
      setSel({ day: "", a: s, b: "" });
      onPick({ a: s, b: "", done: false });
      return;
    }
    setSel({ day: "", a: sel.a, b: s });
    onPick({ a: sel.a, b: s, done: true });
  }

  function onKey(e: KeyboardEvent) {
    const step = ({ ArrowLeft: -1, ArrowRight: 1, ArrowUp: -7, ArrowDown: 7 } as Record<string, number>)[e.key];
    let next: Date | null = null;
    if (step) next = addDays(focus, step);
    else if (e.key === "PageUp" || e.key === "PageDown") {
      const k = e.key === "PageUp" ? -1 : 1;
      next = new Date(focus.getFullYear(), focus.getMonth() + k, Math.min(focus.getDate(), 28));
    } else if (e.key === "Home") next = addDays(focus, -focus.getDay());
    else if (e.key === "End") next = addDays(focus, 6 - focus.getDay());
    else if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      pick(isoDay(focus));
      return;
    }
    if (!next) return;
    e.preventDefault();
    setKeyed(true);
    moveTo(next);
  }

  const y = view.getFullYear();
  const m = view.getMonth();
  const first = addDays(view, -view.getDay());
  const end = range ? sel.b || (sel.a && hover >= sel.a ? hover : "") : "";
  const prevOff = !!min && isoDay(addDays(view, -1)) < min;
  const nextOff = !!max && isoDay(new Date(y, m + 1, 1)) > max;
  const days = weekdays(locale);

  return (
    <div className="cal" onMouseLeave={() => setHover("")}>
      <div className="cal-head">
        <button
          type="button"
          className="cal-nav"
          aria-label={t("picker.prevMonth")}
          disabled={prevOff}
          onClick={() => moveTo(new Date(y, m - 1, 1))}
        >
          <ChevronLeft size={16} />
        </button>
        <b aria-live="polite">{monthTitle(y, m, locale)}</b>
        <button
          type="button"
          className="cal-nav"
          aria-label={t("picker.nextMonth")}
          disabled={nextOff}
          onClick={() => moveTo(new Date(y, m + 1, 1))}
        >
          <ChevronRight size={16} />
        </button>
      </div>
      <div className="cal-week" aria-hidden="true">
        {days.map((w, i) => (
          <span key={w} className={i === 0 ? "is-sun" : i === 6 ? "is-sat" : ""}>
            {w}
          </span>
        ))}
      </div>
      <div className="cal-grid" role="grid" ref={grid} onKeyDown={onKey}>
        {Array.from({ length: 42 }, (_, i) => {
          const d = addDays(first, i);
          const s = isoDay(d);
          const on = range ? s === sel.a || (!!end && s === end) : s === sel.day;
          const cls = [
            "cal-day",
            d.getMonth() !== m && "is-out",
            s === now && "is-today",
            d.getDay() === 0 ? "is-sun" : d.getDay() === 6 ? "is-sat" : "",
            on && "is-on",
            range && s === sel.a && "is-a",
            range && !!end && s === end && "is-b",
            range && sel.a && end && s > sel.a && s < end && "is-mid",
            isoDay(focus) === s && "is-focus",
          ]
            .filter(Boolean)
            .join(" ");
          return (
            <button
              key={s}
              type="button"
              className={cls}
              disabled={out(s)}
              tabIndex={isoDay(focus) === s ? 0 : -1}
              aria-label={speakDay(d, locale)}
              aria-pressed={on}
              onClick={() => {
                setFocus(d);
                pick(s);
              }}
              onMouseEnter={() => range && sel.a && !sel.b && setHover(s)}
            >
              {d.getDate()}
            </button>
          );
        })}
      </div>
      <div className="cal-foot">
        {range ? (
          <span className="cal-sum">
            {sel.a
              ? sel.b
                ? t("picker.rangeSum", {
                    a: readShortDay(sel.a, locale),
                    b: readShortDay(sel.b, locale),
                    nights: nights(sel.a, sel.b),
                    days: nights(sel.a, sel.b) + 1,
                  })
                : t("picker.pickEnd", { a: readShortDay(sel.a, locale) })
              : t("picker.pickStart")}
          </span>
        ) : null}
        <button
          type="button"
          className="cal-today"
          disabled={out(now)}
          onClick={() => {
            moveTo(dayOf(now));
            pick(now);
          }}
        >
          {t("picker.today")}
        </button>
      </div>
    </div>
  );
}

/** Today, or the nearest day the field allows. */
function clampDay(d: string, min?: string | null, max?: string | null): string {
  if (min && d < min) return min;
  if (max && d > max) return max;
  return d;
}
