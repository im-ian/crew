import { useState, type CSSProperties } from "react";
import { commitMetric, formatMetric, snapMetric, type Metric } from "../fontSize";
import { useT } from "../LocaleContext";

type Props = {
  id: string;
  label: string;
  value: number;
  spec: Metric;
  unit: string;
  preview: string;
  /** How the sample sentence shows this one setting. */
  previewStyle: CSSProperties;
  /** A phone's setting that can follow the PC: the reset goes back to that. */
  follow?: { following: boolean; onFollow: () => void };
  onCommit: (next: number) => void;
};

/** A number, −/+, and a reset. A bad draft is dropped; a draft past the range snaps. */
export function TypeMetric({ id, label, value, spec, unit, preview, previewStyle, follow, onCommit }: Props) {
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

  return (
    <div className="type-metric">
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
        <input
          id={id}
          className="textin type-metric-in"
          inputMode="decimal"
          autoComplete="off"
          spellCheck={false}
          aria-label={label}
          value={shown}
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
        <button
          type="button"
          className="type-metric-btn"
          aria-label={t("settings.type.up", { label })}
          disabled={value >= spec.max}
          onClick={() => nudge(1)}
        >
          +
        </button>
        <button
          type="button"
          className="ghost sm"
          disabled={follow ? follow.following : value === spec.base}
          onClick={() => {
            setDraft(null);
            if (follow) follow.onFollow();
            else onCommit(spec.base);
          }}
        >
          {t(follow ? "settings.type.follow" : "settings.type.reset")}
        </button>
      </div>
      <p className="type-metric-preview" style={previewStyle}>
        {preview}
      </p>
    </div>
  );
}
