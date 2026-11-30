import { useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { createPortal } from "react-dom";
import { useMobile } from "../mobile";
import { BottomSheet } from "./BottomSheet";

/**
 * Where a picker opens: a popover under its field on a desktop, the app's
 * BottomSheet on a phone. Escape or a click outside closes it, and focus
 * goes back to the field. The card clips what sticks out of it, so the
 * popover lives at the top of the page.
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
    if (sheet) return;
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
  }, [anchor, onClose, sheet]);

  if (sheet) {
    return (
      <BottomSheet open title={title} onClose={onClose} className="picker-sheet">
        {children}
      </BottomSheet>
    );
  }
  return createPortal(
    <div
      ref={box}
      className={"picker-layer is-pop" + (wide ? " is-wide" : "")}
      role="dialog"
      aria-label={title}
      style={{ left: at?.left ?? -9999, top: at?.top ?? -9999 }}
    >
      {children}
    </div>,
    document.body,
  );
}
