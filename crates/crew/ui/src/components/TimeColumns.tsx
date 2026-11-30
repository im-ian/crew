import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { minuteSteps, parseTyped, readTime } from "../answerKinds";
import { useLocale, useT } from "../LocaleContext";

const pad = (n: number) => String(n).padStart(2, "0");

/**
 * A time: 오전/오후, the hour, the minute (on `step`) as three columns, and a
 * box to type it into (`15:30`, `오후 3:30`, `3시 30분`).
 */
export function TimeColumns({
  value,
  step = 5,
  onPick,
}: {
  value: string;
  step?: number;
  onPick: (hhmm: string) => void;
}) {
  const t = useT();
  const { locale } = useLocale();
  const mins = minuteSteps(step);
  const [h, m] = (value || "09:00").split(":").map(Number);
  const minute = mins.reduce((best, x) => (Math.abs(x - m) < Math.abs(best - m) ? x : best), mins[0]);
  const pm = h >= 12;
  const h12 = h % 12 || 12;
  const [typed, setTyped] = useState(readTime(`${pad(h)}:${pad(minute)}`, locale));
  const [bad, setBad] = useState(false);
  const cols = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    setTyped(readTime(`${pad(h)}:${pad(minute)}`, locale));
  }, [h, minute, locale]);
  // Each column opens scrolled to what is picked.
  useEffect(() => {
    cols.current?.querySelectorAll<HTMLElement>(".time-col").forEach((c) => {
      const on = c.querySelector<HTMLElement>(".is-on");
      if (on) c.scrollTop = on.offsetTop - c.clientHeight / 2 + on.offsetHeight / 2;
    });
  }, []);

  const emit = (hh: number, mm: number) => onPick(`${pad(hh)}:${pad(mm)}`);

  function commit() {
    const got = parseTyped(typed, step);
    if (!got) {
      setBad(true);
      return;
    }
    setBad(false);
    onPick(got);
  }

  function colKeys(e: KeyboardEvent<HTMLDivElement>) {
    if (e.key !== "ArrowUp" && e.key !== "ArrowDown") return;
    const b = (e.target as HTMLElement).closest("button");
    if (!b) return;
    e.preventDefault();
    const sib = (e.key === "ArrowUp" ? b.previousElementSibling : b.nextElementSibling) as HTMLButtonElement | null;
    sib?.click();
    sib?.focus();
  }

  return (
    <div className="time-pick">
      <input
        className={"textin time-type" + (bad ? " is-bad" : "")}
        value={typed}
        spellCheck={false}
        aria-label={t("picker.typeTime")}
        aria-invalid={bad}
        onChange={(e) => {
          setTyped(e.target.value);
          setBad(false);
        }}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
          e.preventDefault();
          commit();
        }}
      />
      <div className="time-cols" ref={cols} onKeyDown={colKeys}>
        <div className="time-col" role="listbox" aria-label={t("picker.ampm")}>
          {[false, true].map((p) => (
            <button
              key={String(p)}
              type="button"
              role="option"
              aria-selected={pm === p}
              className={pm === p ? "is-on" : ""}
              onClick={() => emit((h % 12) + (p ? 12 : 0), minute)}
            >
              {p ? t("picker.pm") : t("picker.am")}
            </button>
          ))}
        </div>
        <div className="time-col" role="listbox" aria-label={t("picker.hour")}>
          {Array.from({ length: 12 }, (_, i) => i + 1).map((x) => (
            <button
              key={x}
              type="button"
              role="option"
              aria-selected={x === h12}
              className={x === h12 ? "is-on" : ""}
              onClick={() => emit((x % 12) + (pm ? 12 : 0), minute)}
            >
              {x}
            </button>
          ))}
        </div>
        <div className="time-col" role="listbox" aria-label={t("picker.minute")}>
          {mins.map((x) => (
            <button
              key={x}
              type="button"
              role="option"
              aria-selected={x === minute}
              className={x === minute ? "is-on" : ""}
              onClick={() => emit(h, x)}
            >
              {pad(x)}
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}
