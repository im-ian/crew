import { useRef, type KeyboardEvent, type PointerEvent } from "react";
import { snap } from "../answerKinds";

/**
 * Crew's slider: a track, its fill and a thumb, not the browser's. Drag or
 * press the track; arrows step, PageUp/PageDown take two steps, Home/End go
 * to the ends.
 */
export function Slider({
  min,
  max,
  step,
  value,
  label,
  unit,
  disabled,
  onChange,
}: {
  min: number;
  max: number;
  step: number;
  value: number;
  label: string;
  unit?: string | null;
  disabled?: boolean;
  onChange: (n: number) => void;
}) {
  const track = useRef<HTMLDivElement | null>(null);
  const span = max - min || 1;
  const pct = ((value - min) / span) * 100;
  const set = (n: number) => {
    const next = snap(n, min, max, step);
    if (next !== value) onChange(next);
  };
  const at = (x: number) => {
    const r = track.current?.getBoundingClientRect();
    if (!r || !r.width) return value;
    return min + ((x - r.left) / r.width) * span;
  };

  function down(e: PointerEvent<HTMLDivElement>) {
    if (disabled) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    e.currentTarget.classList.add("is-drag");
    set(at(e.clientX));
    e.currentTarget.querySelector<HTMLElement>(".slider-thumb")?.focus({ preventScroll: true });
  }

  function keys(e: KeyboardEvent<HTMLDivElement>) {
    if (disabled) return;
    const by = ({ ArrowLeft: -1, ArrowDown: -1, ArrowRight: 1, ArrowUp: 1, PageDown: -2, PageUp: 2 } as Record<string, number>)[e.key];
    if (by) set(value + by * step);
    else if (e.key === "Home") set(min);
    else if (e.key === "End") set(max);
    else return;
    e.preventDefault();
  }

  return (
    <div
      className={"slider" + (disabled ? " is-off" : "")}
      ref={track}
      onPointerDown={down}
      onPointerMove={(e) => e.currentTarget.classList.contains("is-drag") && set(at(e.clientX))}
      onPointerUp={(e) => e.currentTarget.classList.remove("is-drag")}
      onPointerCancel={(e) => e.currentTarget.classList.remove("is-drag")}
    >
      <div className="slider-track">
        <div className="slider-fill" style={{ width: `${pct}%` }} />
      </div>
      <div
        className="slider-thumb"
        role="slider"
        tabIndex={disabled ? -1 : 0}
        aria-label={label}
        aria-valuemin={min}
        aria-valuemax={max}
        aria-valuenow={value}
        aria-valuetext={unit ? `${value}${unit}` : String(value)}
        aria-disabled={disabled || undefined}
        style={{ left: `${pct}%` }}
        onKeyDown={keys}
      />
    </div>
  );
}
