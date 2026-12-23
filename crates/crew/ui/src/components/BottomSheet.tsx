import { useEffect, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Modal } from "./Modal";

type Props = {
  open: boolean;
  title: string;
  /** A small label above the title. */
  label?: string;
  onClose: () => void;
  /** Added to the sheet's `.dialog`. */
  className?: string;
  /** Off while the sheet is out of sight behind something that takes Escape itself. */
  escape?: boolean;
  children: ReactNode;
};

/**
 * A sheet that rises from the bottom of a phone: the app's modal, drawn on
 * `document.body` so it covers a dialog that opened it. It has the modal's
 * title bar and close button, closes on the dimmed area and on Escape (that
 * one only, not the dialog behind it), and keeps the phone's safe areas.
 * Nothing is drawn while it is shut.
 */
export function BottomSheet({ open, title, label, onClose, className, escape = true, children }: Props) {
  useEffect(() => {
    if (!open || !escape) return;
    // Capture, so Escape shuts this sheet before the dialog behind it.
    function onKey(e: KeyboardEvent) {
      if (e.key !== "Escape" || e.isComposing) return;
      e.preventDefault();
      e.stopPropagation();
      onClose();
    }
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [open, escape, onClose]);

  if (!open || typeof document === "undefined") return null;
  return createPortal(
    <Modal open title={title} label={label} onClose={onClose} className={"bottom-sheet" + (className ? " " + className : "")}>
      {children}
    </Modal>,
    document.body,
  );
}
