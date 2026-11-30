import { useState } from "react";
import { ChevronDown } from "../icons";
import { useMobile } from "../mobile";
import { SelectSheet, type SheetOption } from "./SelectSheet";

type Props<T extends string> = {
  value: T;
  options: SheetOption<T>[];
  onChange: (value: T) => void;
  id?: string;
  ariaLabel?: string;
  /** The sheet's title on a phone. Defaults to the field's accessible name. */
  title?: string;
  disabled?: boolean;
  searchable?: boolean;
};

/**
 * A field that picks one of a list. A computer gets the browser's own menu.
 * A phone gets the same field as a button that opens a `SelectSheet`: the
 * browser's picker is a wheel that knows nothing of the app's look.
 */
export function Select<T extends string>({
  value,
  options,
  onChange,
  id,
  ariaLabel,
  title,
  disabled,
  searchable,
}: Props<T>) {
  const mobile = useMobile();
  const [open, setOpen] = useState(false);
  if (!mobile) {
    return (
      <select
        id={id}
        className="textin"
        value={value}
        aria-label={ariaLabel}
        disabled={disabled}
        onChange={(e) => onChange(e.target.value as T)}
      >
        {options.map((o) => (
          <option key={o.value} value={o.value}>
            {o.label}
          </option>
        ))}
      </select>
    );
  }
  const current = options.find((o) => o.value === value);
  return (
    <>
      <button
        type="button"
        id={id}
        className="textin select-trigger"
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={ariaLabel}
        disabled={disabled}
        onClick={() => setOpen(true)}
      >
        <span className="select-trigger-label">{current?.label ?? ""}</span>
        <ChevronDown size={14} />
      </button>
      <SelectSheet
        open={open}
        title={title ?? ariaLabel ?? ""}
        options={options}
        value={value}
        searchable={searchable}
        onChange={onChange}
        onClose={() => setOpen(false)}
      />
    </>
  );
}
