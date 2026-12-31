import { useEffect, useLayoutEffect, useRef, useState, type ComponentType, type MouseEvent } from "react";
import { Check } from "../icons";
import { fitAxis, liftBy, MENU_MARGIN } from "../menuFit";

/**
 * A row's icon, one of `../icons`. Every row says one, so a new row cannot
 * leave it out. Null is for a list of names to pick from (groups), and then
 * for every row of that list, so its words start on one line.
 */
export type MenuIcon = ComponentType<{ size?: number }> | null;

export type MenuEntry =
  | {
      type: "action";
      label: string;
      hint?: string;
      /** A row that is on or off: a check at its end when on. */
      checked?: boolean;
      /** Shown on hover, as why a row is greyed out. */
      title?: string;
      danger?: boolean;
      disabled?: boolean;
      icon: MenuIcon;
      onClick: () => void;
    }
  | { type: "sep" }
  | { type: "label"; label: string }
  | { type: "sub"; label: string; icon: MenuIcon; items: MenuEntry[] };

type Props = {
  open: boolean;
  x: number;
  y: number;
  items: MenuEntry[];
};

/**
 * Takes an open menu down on a press or a wheel outside `within`, Escape
 * (with `escape`), and when the window loses focus or changes size.
 */
export function useMenuDismiss(open: boolean, within: string, close: () => void, escape = true) {
  const latest = useRef(close);
  latest.current = close;
  useEffect(() => {
    if (!open) return;
    const done = () => latest.current();
    const outside = (e: Event) => {
      if (!(e.target instanceof Element && e.target.closest(within))) done();
    };
    const key = (e: KeyboardEvent) => {
      if (!escape || e.key !== "Escape") return;
      e.preventDefault();
      e.stopImmediatePropagation();
      done();
    };
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("wheel", outside, true);
    window.addEventListener("keydown", key, true);
    window.addEventListener("blur", done);
    window.addEventListener("resize", done);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("wheel", outside, true);
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("blur", done);
      window.removeEventListener("resize", done);
    };
  }, [open, within, escape]);
}

export function ContextMenu({ open, x, y, items }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ left: x, top: y, subsLeft: false });
  // Measured before paint, so a menu opened by the window's edge never shows
  // cut off first. The pointer is the corner it grows from.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!open || !el) return;
    // Measured in the corner, where the window's edge cannot squeeze it.
    el.style.left = "0px";
    el.style.top = "0px";
    const { width, height } = el.getBoundingClientRect();
    const left = fitAxis(x, width, window.innerWidth);
    const top = fitAxis(y, height, window.innerHeight);
    // A submenu opens to the right; when that runs out, every one opens left.
    const subsLeft = left + width + SUB_WIDTH > window.innerWidth - MENU_MARGIN;
    el.style.left = left + "px";
    el.style.top = top + "px";
    setPos((p) =>
      p.left === left && p.top === top && p.subsLeft === subsLeft ? p : { left, top, subsLeft },
    );
  }, [open, x, y, items]);
  useMenuArrows(open, ref);
  return (
    <div
      ref={ref}
      className={"ctx" + (open ? " open" : "") + (pos.subsLeft ? " subs-left" : "")}
      style={open ? { left: pos.left, top: pos.top } : { left: x, top: y }}
      onClick={(e) => e.stopPropagation()}
    >
      {open ? <MenuList items={items} /> : null}
    </div>
  );
}

const ROWS = ":scope > button:not(:disabled):not([hidden]), :scope > .ctx-sub > button";

/**
 * Up, Down, Home and End walk an open menu's rows; Enter presses the focused
 * one. Closing it hands the focus back to where it was.
 */
function useMenuArrows(open: boolean, ref: React.RefObject<HTMLDivElement | null>) {
  useEffect(() => {
    if (!open) return;
    const before = document.activeElement;
    // Whether focus came into the menu, by the arrows or by whoever opened it.
    let entered = false;
    const inside = (e: FocusEvent) => {
      if (ref.current?.contains(e.target as Node)) entered = true;
    };
    const key = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey || e.shiftKey || e.isComposing) return;
      const rows = [...(ref.current?.querySelectorAll<HTMLElement>(ROWS) ?? [])];
      if (!rows.length) return;
      const at = rows.indexOf(document.activeElement as HTMLElement);
      const to =
        e.key === "ArrowDown" ? (at + 1) % rows.length
        : e.key === "ArrowUp" ? (at <= 0 ? rows.length - 1 : at - 1)
        : e.key === "Home" ? 0
        : e.key === "End" ? rows.length - 1
        : null;
      if (to === null) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      rows[to].focus();
    };
    window.addEventListener("keydown", key, true);
    document.addEventListener("focusin", inside);
    return () => {
      window.removeEventListener("keydown", key, true);
      document.removeEventListener("focusin", inside);
      const now = document.activeElement;
      if (entered && (!now || now === document.body) && before instanceof HTMLElement) {
        before.focus({ preventScroll: true });
      }
    };
  }, [open, ref]);
}

/** `.ctx.nested`'s min-width, the room a submenu wants beside its menu. */
const SUB_WIDTH = 148;

/** A submenu by the window's bottom moves up until all of it shows. */
function liftSubmenu(e: MouseEvent<HTMLDivElement>) {
  const nested = e.currentTarget.querySelector<HTMLElement>(":scope > .ctx.nested");
  if (!nested) return;
  nested.style.transform = "";
  const lift = liftBy(nested.getBoundingClientRect().bottom, window.innerHeight);
  if (lift) nested.style.transform = `translateY(${-lift}px)`;
}

/** Decoration: the label beside it says the same. */
function RowIcon({ icon: Glyph }: { icon: MenuIcon }) {
  return Glyph ? (
    <span className="ctx-ico" aria-hidden="true">
      <Glyph size={14} />
    </span>
  ) : null;
}

function MenuList({ items }: { items: MenuEntry[] }) {
  return (
    <>
      {items.map((item, i) => {
        if (item.type === "sep") {
          return <div key={"sep-" + i} className="ctx-sep" />;
        }
        if (item.type === "label") {
          return (
            <div key={"lab-" + i} className="ctx-label">
              {item.label}
            </div>
          );
        }
        if (item.type === "sub") {
          return (
            <div key={"sub-" + i} className="ctx-sub" onMouseEnter={liftSubmenu}>
              <button type="button">
                <RowIcon icon={item.icon} />
                {item.label}
                <span className="ctx-caret">›</span>
              </button>
              <div className="ctx nested">
                <MenuList items={item.items} />
              </div>
            </div>
          );
        }
        return (
          <button
            key={"act-" + i}
            type="button"
            className={item.danger ? "ctx-remove" : undefined}
            disabled={item.disabled}
            title={item.title}
            aria-pressed={item.checked}
            onClick={item.onClick}
          >
            <RowIcon icon={item.icon} />
            {item.label}
            {item.hint ? <span className="ctx-hint">{item.hint}</span> : null}
            {item.checked ? <span className="ctx-hint ctx-check"><Check size={14} /></span> : null}
          </button>
        );
      })}
    </>
  );
}
