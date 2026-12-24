import { useState } from "react";
import { commitMetric, formatMetric, snapMetric, type Metric } from "../fontSize";
import { RotateCcw } from "../icons";
import { useT } from "../LocaleContext";

type Props = {
  id: string;
  label: string;
  value: number;
  spec: Metric;
  unit: string;
  /** Offers a way back to the default once the value is not it. */
  resettable?: boolean;
  onCommit: (next: number) => void;
};

/** −, a number, +, in one box. A bad draft is dropped; a draft past the range snaps. */
export function TypeMetric({ id, label, value, spec, unit, resettable, onCommit }: Props) {
  const t = useT();
  const [draft, setDraft] = useState<string | null>(null);
  const shown = draft ?? formatMetric(value, spec.step);

  function commit(raw: string | null) {
    setDraft(null);
    if (raw == null) return;
    const next = commitMetric(raw, spec);
    if (next == null || next === value) return;
    onCommit(next);
  }

  function nudge(dir: number) {
    const from = draft != null ? (commitMetric(draft, spec) ?? value) : value;
    setDraft(null);
    onCommit(snapMetric(from + dir * spec.step, spec.min, spec.max, spec.step));
  }

  const reset = t("settings.type.reset");
  return (
    <div className="type-metric">
      {resettable && value !== spec.base ? (
        <button
          type="button"
          className="icon-btn type-metric-reset"
          title={reset}
          aria-label={reset}
          onClick={() => {
            setDraft(null);
            onCommit(spec.base);
          }}
        >
          <RotateCcw />
        </button>
      ) : null}
      <div className="type-metric-ctl">
        <button
          type="button"
          className="type-metric-btn"
          aria-label={t("settings.type.down", { label })}
          disabled={value <= spec.min}
          onClick={() => nudge(-1)}
        >
          −
        </button>
        <label className="type-metric-value">
          <input
            id={id}
            className="textin type-metric-in"
            inputMode="decimal"
            autoComplete="off"
            spellCheck={false}
            aria-label={label}
            value={shown}
            style={{ width: `${Math.max(1, shown.length)}ch` }}
            onChange={(e) => setDraft(e.target.value)}
            onBlur={() => commit(draft)}
            onKeyDown={(e) => {
              if (e.key === "Enter") e.currentTarget.blur();
              if (e.key === "ArrowUp" || e.key === "ArrowDown") {
                e.preventDefault();
                nudge(e.key === "ArrowUp" ? 1 : -1);
              }
            }}
          />
          {unit ? <span className="type-metric-unit">{unit}</span> : null}
        </label>
        <button
          type="button"
          className="type-metric-btn"
          aria-label={t("settings.type.up", { label })}
          disabled={value >= spec.max}
          onClick={() => nudge(1)}
        >
          +
        </button>
      </div>
    </div>
  );
}
