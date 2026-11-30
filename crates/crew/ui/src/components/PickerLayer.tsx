import { useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { createPortal } from "react-dom";
import { useT } from "../LocaleContext";
import { useMobile } from "../mobile";

/**
 * Where a picker opens: a popover under its field on a desktop, a sheet from
 * the bottom on a phone (as the app's dialogs do there). Escape, a click
 * outside, or 완료 close it, and focus goes back to the field. The card
 * clips what sticks out of it, so the layer lives at the top of the page.
 */
export function PickerLayer({
  anchor,
  title,
  wide,
  onClose,
  children,
}: {
  anchor: RefObject<HTMLElement | null>;
  title: string;
  wide?: boolean;
  onClose: () => void;
  children: ReactNode;
}) {
  const t = useT();
  const sheet = useMobile();
  const box = useRef<HTMLDivElement | null>(null);
  const [at, setAt] = useState<{ left: number; top: number } | null>(null);

  useLayoutEffect(() => {
    if (sheet) return;
    const place = () => {
      const a = anchor.current?.getBoundingClientRect();
      const el = box.current;
      if (!a || !el) return;
      const w = el.offsetWidth;
      const h = el.offsetHeight;
      const left = Math.max(8, Math.min(a.left, window.innerWidth - w - 8));
      let top = a.bottom + 6;
      // Not enough room below: above the field instead.
      if (top + h > window.innerHeight - 8 && a.top - h - 6 > 8) top = a.top - h - 6;
      setAt({ left, top });
    };
    place();
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    return () => {
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
    };
  }, [anchor, sheet]);

  useEffect(() => {
    const field = anchor.current;
    const onDown = (e: PointerEvent) => {
      const target = e.target as Node;
      if (box.current?.contains(target) || field?.contains(target)) return;
      onClose();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      onClose();
    };
    document.addEventListener("pointerdown", onDown, true);
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("pointerdown", onDown, true);
      document.removeEventListener("keydown", onKey, true);
      field?.focus({ preventScroll: true });
    };
  }, [anchor, onClose]);

  return createPortal(
    <>
      {sheet ? <div className="picker-back" aria-hidden="true" /> : null}
      <div
        ref={box}
        className={"picker-layer " + (sheet ? "is-sheet" : "is-pop") + (wide ? " is-wide" : "")}
        role="dialog"
        aria-label={title}
        style={sheet ? undefined : { left: at?.left ?? -9999, top: at?.top ?? -9999 }}
      >
        {sheet ? (
          <>
            <div className="picker-grab" aria-hidden="true" />
            <div className="picker-head">
              <b>{title}</b>
              <button type="button" className="picker-done" onClick={onClose}>
                {t("picker.done")}
              </button>
            </div>
          </>
        ) : null}
        {children}
      </div>
    </>,
    document.body,
  );
}
