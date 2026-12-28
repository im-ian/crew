import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { allPicked, toggleAll } from "../choiceView";
import { Check, X } from "../icons";
import { koAnd } from "../koParticle";
import { useLocale, useT } from "../LocaleContext";
import { useMobile } from "../mobile";
import { pictureLayout, stripSize, useKeyboardUp, useRoomy, useStripRoom } from "../selectPictures";
import { BottomSheet } from "./BottomSheet";
import { SheetPictures, type SheetPicturesOf } from "./ChoiceMedia";

export type SheetOption<T extends string = string> = {
  value: T;
  label: string;
  /** A quieter line after the label: an id, a count. Searched too. */
  hint?: string;
  /** A question card's option: its letter, as the card shows it. */
  badge?: string;
  /** A question card's option: the line under its name, shown in full. */
  desc?: string;
  /** A question card's option: the asker recommends it. */
  recommended?: boolean;
  /** Stands alone: select-all leaves it out, and picking it clears the rest. */
  exclusive?: boolean;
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
  /**
   * A question card's options: a line on what may be picked, the search
   * always on top, rows with the card's letters, the full description under
   * each name and a box or a circle at the end, and (for several) a done
   * button that counts the picks.
   */
  choice?: boolean;
  /** Clears every pick (choice, several): the sheet's 모두 지우기. */
  onClear?: () => void;
  /**
   * The lede's 모두 선택 (choice, several): every pick as it should now be, in
   * the options' order. While searching it turns only the rows shown.
   */
  onPickMany?: (picked: T[]) => void;
  /** The card has its own field to type an answer in: an empty search says so. */
  typeable?: boolean;
  /**
   * The question's pictures (choice): the sheet covers the card that shows
   * them, so it shows them too.
   */
  pictures?: SheetPicturesOf;
};

/** How many rows a list may have before it gets a search field. */
export const SEARCH_AFTER = 8;

/**
 * The phone's way to choose one of several: a sheet from the bottom with the
 * choices as rows and a check on the current one. Picking a row sets it and
 * shuts the sheet. On a computer the same sheet is a window in the middle.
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
  choice = false,
  onClear,
  onPickMany,
  typeable = false,
  pictures,
}: Props<T>) {
  const { locale, t } = useLocale();
  const [query, setQuery] = useState("");
  const searchRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) setQuery("");
  }, [open]);
  const search = choice || (searchable ?? options.length > SEARCH_AFTER);
  const needle = query.trim().toLowerCase();
  const shown = needle
    ? options.filter((o) =>
        [o.label, o.hint, o.badge, o.desc].some((s) => (s || "").toLowerCase().includes(needle)),
      )
    : options;
  const count = multi ? picked.length : 0;
  const phone = useMobile();
  const roomy = useRoomy();
  const keyboard = useKeyboardUp();
  const layout = choice && pictures?.images.length ? pictureLayout(pictures.images, phone, roomy) : null;
  const strip = layout === "strip";
  const room = useStripRoom(open && strip, listRef, `${needle}:${shown.length}`);
  const size = strip ? stripSize(room, phone && keyboard) : "full";
  // Korean takes the words with their particle: ‘스켈’과, ‘결제’와.
  const quoted = `‘${query.trim()}’` + (locale === "ko" ? koAnd(query.trim()) : "");

  const found = shown.map((o) => ({ id: o.value as string, label: o.label, exclusive: o.exclusive }));
  const allOn = allPicked(found, picked);
  // One match is its own row's tap. The count is what select-all covers.
  const offerAll = multi && !!onPickMany && shown.length > (needle ? 1 : 2);
  const foundCount = toggleAll(found, []).length;
  function pickShown() {
    const nextShown = new Set(toggleAll(found, picked));
    const shownIds = new Set(found.map((o) => o.id));
    const clearing = nextShown.size === 0;
    onPickMany?.(
      options
        .map((o) => o.value)
        .filter((v) => {
          if (shownIds.has(v)) return nextShown.has(v);
          if (!picked.includes(v)) return false;
          // Turning the shown rows on drops a hidden option that stands alone.
          if (!clearing && options.find((o) => o.value === v)?.exclusive) return false;
          return true;
        }),
    );
  }

  // ↑ and ↓ walk from the search field through the rows; Space or Enter on
  // a row is the button's own click.
  function walk(e: KeyboardEvent, from: HTMLElement) {
    if (!choice || (e.key !== "ArrowDown" && e.key !== "ArrowUp") || e.nativeEvent.isComposing) return;
    const rows = Array.from(listRef.current?.querySelectorAll<HTMLElement>(".select-row") ?? []);
    const stops = [searchRef.current, ...rows].filter((x): x is HTMLElement => !!x);
    const at = stops.indexOf(from);
    const next = stops[Math.max(0, Math.min(stops.length - 1, at + (e.key === "ArrowDown" ? 1 : -1)))];
    if (!next || next === from) return;
    e.preventDefault();
    next.focus();
  }

  function clearSearch() {
    setQuery("");
    searchRef.current?.focus();
  }

  const field = search ? (
    <input
      ref={searchRef}
      className="textin select-search"
      type={choice ? "text" : "search"}
      value={query}
      placeholder={t("select.search")}
      aria-label={t("select.search")}
      autoComplete="off"
      spellCheck={false}
      onChange={(e) => setQuery(e.target.value)}
      onKeyDown={(e) => walk(e, e.currentTarget)}
    />
  ) : null;

  return (
    <BottomSheet
      open={open}
      title={title}
      onClose={onClose}
      // While its big view is up the sheet is out of sight, and an Escape in
      // the chat bar under that view is not for it.
      escape={!(layout && pictures?.viewing)}
      className={
        "select-sheet" +
        (choice ? " is-choice" : "") +
        (layout === "side" ? " has-side" : layout === "wide" ? " has-wide" : "") +
        // The big view sits in #root, which on a phone is under every sheet.
        (layout && pictures?.viewing ? " is-behind" : "")
      }
    >
      {choice ? (
        <div className="select-lede">
          <span>{t(multi ? "select.ledeMulti" : "select.ledeOne", { count: options.length })}</span>
          {offerAll ? (
            <button type="button" className="choice-all" onClick={pickShown}>
              {needle
                ? t(allOn ? "select.noneFound" : "select.allFound", { count: foundCount })
                : t(allOn ? "thread.choiceNone" : "thread.choiceAll")}
            </button>
          ) : null}
        </div>
      ) : null}
      {/* One place in every layout, so a window that crosses 960px keeps the
          search and the list as they were; the side layout places it by CSS. */}
      {layout && pictures ? (
        <SheetPictures {...pictures} layout={layout} compact={size === "compact"} hidden={size === "hidden"} />
      ) : null}
      {choice ? (
        <div className="select-search-box">
          {field}
          {query ? (
            <button
              type="button"
              className="select-search-clear"
              aria-label={t("select.clearSearch")}
              title={t("select.clearSearch")}
              onClick={clearSearch}
            >
              <X size={12} />
            </button>
          ) : null}
        </div>
      ) : (
        field
      )}
      {choice && needle && shown.length ? (
        <p className="select-matches" aria-live="polite">
          {t("select.matches", { query: quoted, count: shown.length })}
        </p>
      ) : null}
      <div
        ref={listRef}
        className="select-list"
        role="listbox"
        aria-label={title}
        aria-multiselectable={multi || undefined}
        onKeyDown={(e) => walk(e, e.target as HTMLElement)}
      >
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
              {choice ? (
                <ChoiceRow option={o} on={on} multi={multi} needle={needle} />
              ) : (
                <>
                  <span className="select-row-check" aria-hidden="true">
                    {on ? <Check size={16} /> : null}
                  </span>
                  <span className="select-row-label">{o.label}</span>
                  {o.hint ? <span className="select-row-hint">{o.hint}</span> : null}
                </>
              )}
            </button>
          );
        })}
        {shown.length === 0 && choice ? (
          <div className="select-empty is-choice">
            <p className="select-empty-title">
              {t("select.noMatch", { query: quoted })}
            </p>
            <p className="select-empty-hint">{t(typeable ? "select.noMatchTyped" : "select.noMatchWords")}</p>
            <button type="button" className="ghost sm" onClick={clearSearch}>
              {t("select.clearSearch")}
            </button>
          </div>
        ) : shown.length === 0 ? (
          <p className="select-empty">{t("select.none")}</p>
        ) : null}
      </div>
      {multi && choice ? (
        <div className="actions select-foot">
          <button type="button" className="ghost" disabled={!count} onClick={onClear}>
            {t("select.clearAll")}
          </button>
          <button type="button" className="primary wide" onClick={onClose}>
            {count ? t("select.pickedDone", { count }) : t("select.closeNone")}
          </button>
        </div>
      ) : multi ? (
        <div className="actions">
          <button type="button" className="primary" onClick={onClose}>
            {t("select.done")}
          </button>
        </div>
      ) : null}
    </BottomSheet>
  );
}

/** A question card's option in the sheet: letter, name, full description, mark. */
function ChoiceRow({ option: o, on, multi, needle }: { option: SheetOption; on: boolean; multi: boolean; needle: string }) {
  const t = useT();
  return (
    <>
      {o.badge ? <span className="choice-badge select-badge">{o.badge}</span> : null}
      <span className="select-copy">
        {o.label || o.recommended ? (
          <span className="select-name">
            {marked(o.label, needle)}
            {o.recommended ? (
              <>
                {o.label ? " " : null}
                <span className="choice-rec">{t("thread.choiceRecommended")}</span>
              </>
            ) : null}
          </span>
        ) : null}
        {o.desc ? <span className="select-desc">{marked(o.desc, needle)}</span> : null}
      </span>
      <span className={multi ? "select-box" : "select-radio"} aria-hidden="true">
        {multi && on ? <Check size={13} /> : null}
      </span>
    </>
  );
}

/** The text with each place the search matched (any case) marked. */
export function marked(text: string, needle: string): ReactNode {
  if (!needle || !text) return text;
  const lower = text.toLowerCase();
  const parts: ReactNode[] = [];
  let from = 0;
  for (let at = lower.indexOf(needle); at >= 0; at = lower.indexOf(needle, from)) {
    if (at > from) parts.push(text.slice(from, at));
    parts.push(
      <mark className="select-hit" key={at}>
        {text.slice(at, at + needle.length)}
      </mark>,
    );
    from = at + needle.length;
  }
  if (!parts.length) return text;
  if (from < text.length) parts.push(text.slice(from));
  return parts;
}
