import { useState } from "react";
import { ChevronDown } from "../icons";
import { useMobile } from "../mobile";
import { SelectSheet } from "./SelectSheet";

type Option<T extends string> = {
  value: T;
  label: string;
};

type Props<T extends string> = {
  value: T;
  options: Option<T>[];
  onChange: (value: T) => void;
  /** Shown, not changed here: a phone shows the laptop's choice. */
  disabled?: boolean;
  /** What is being chosen. Titles the sheet a phone opens. */
  title?: string;
  /**
   * Whether a phone gets a sheet in place of the row of buttons. By default
   * it does from four choices up, where the buttons get too narrow to read.
   * A switch of two, or a short row of three, stays as it is.
   */
  sheet?: boolean;
};

/** From this many choices a phone opens a sheet instead of a row of buttons. */
export const SHEET_FROM = 4;

export function Seg<T extends string>({ value, options, onChange, disabled, title, sheet }: Props<T>) {
  const mobile = useMobile();
  const [open, setOpen] = useState(false);
  if (mobile && (sheet ?? options.length >= SHEET_FROM)) {
    const current = options.find((o) => o.value === value);
    return (
      <>
        <button
          type="button"
          className="textin select-trigger"
          aria-haspopup="dialog"
          aria-expanded={open}
          aria-label={title}
          disabled={disabled}
          onClick={() => setOpen(true)}
        >
          <span className="select-trigger-label">{current?.label ?? ""}</span>
          <ChevronDown size={14} />
        </button>
        <SelectSheet
          open={open}
          title={title ?? current?.label ?? ""}
          options={options}
          value={value}
          searchable={false}
          onChange={onChange}
          onClose={() => setOpen(false)}
        />
      </>
    );
  }
  return (
    <div className="seg" data-cols={options.length}>
      {options.map((opt) => (
        <button
          key={opt.value || "default"}
          type="button"
          className={value === opt.value ? "on" : ""}
          disabled={disabled}
          onClick={() => onChange(opt.value)}
        >
          {opt.label}
        </button>
      ))}
    </div>
  );
}
