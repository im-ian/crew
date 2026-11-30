import { useEffect, useState } from "react";
import { Check } from "../icons";
import { useT } from "../LocaleContext";
import { BottomSheet } from "./BottomSheet";

export type SheetOption<T extends string = string> = {
  value: T;
  label: string;
  /** A quieter line after the label: an id, a count. Searched too. */
  hint?: string;
};

type Props<T extends string> = {
  open: boolean;
  title: string;
  options: SheetOption<T>[];
  value: T;
  onChange: (value: T) => void;
  onClose: () => void;
  /** A search field above the list. By default it appears past eight rows. */
  searchable?: boolean;
  /**
   * Several may be checked: `picked` holds them, a row toggles itself
   * through `onChange`, and the sheet stays open until it is closed.
   */
  multi?: boolean;
  picked?: T[];
};

/** How many rows a list may have before it gets a search field. */
export const SEARCH_AFTER = 8;

/**
 * The phone's way to choose one of several: a sheet from the bottom with the
 * choices as rows and a check on the current one. Picking a row sets it and
 * shuts the sheet.
 */
export function SelectSheet<T extends string>({
  open,
  title,
  options,
  value,
  onChange,
  onClose,
  searchable,
  multi = false,
  picked = [],
}: Props<T>) {
  const t = useT();
  const [query, setQuery] = useState("");
  useEffect(() => {
    if (!open) setQuery("");
  }, [open]);
  const search = searchable ?? options.length > SEARCH_AFTER;
  const needle = query.trim().toLowerCase();
  const shown = needle
    ? options.filter((o) => `${o.label} ${o.hint ?? ""}`.toLowerCase().includes(needle))
    : options;

  return (
    <BottomSheet open={open} title={title} onClose={onClose} className="select-sheet">
      {search ? (
        <input
          className="textin select-search"
          type="search"
          value={query}
          placeholder={t("select.search")}
          aria-label={t("select.search")}
          autoComplete="off"
          spellCheck={false}
          onChange={(e) => setQuery(e.target.value)}
        />
      ) : null}
      <div className="select-list" role="listbox" aria-label={title} aria-multiselectable={multi || undefined}>
        {shown.map((o) => {
          const on = multi ? picked.includes(o.value) : o.value === value;
          return (
            <button
              key={o.value || "default"}
              type="button"
              role="option"
              aria-selected={on}
              className={"select-row" + (on ? " on" : "")}
              onClick={() => {
                onChange(o.value);
                if (!multi) onClose();
              }}
            >
              <span className="select-row-check" aria-hidden="true">
                {on ? <Check size={16} /> : null}
              </span>
              <span className="select-row-label">{o.label}</span>
              {o.hint ? <span className="select-row-hint">{o.hint}</span> : null}
            </button>
          );
        })}
        {shown.length === 0 ? <p className="select-empty">{t("select.none")}</p> : null}
      </div>
      {multi ? (
        <div className="actions">
          <button type="button" className="primary" onClick={onClose}>
            {t("select.done")}
          </button>
        </div>
      ) : null}
    </BottomSheet>
  );
}
