import { useEffect, useRef, useState, type SyntheticEvent } from "react";
import { createPortal } from "react-dom";
import { useT } from "../LocaleContext";
import { Modal } from "./Modal";

/**
 * Cards whose close is being written, with the words so far. A row the thread
 * drops and draws again opens the dialog as it was.
 */
const closing = new Map<string, string>();

export function cardIsClosing(cardId: string): boolean {
  return closing.has(cardId);
}

/** Opens the dialog again with these words, after a close that did not go. */
export function keepCloseNote(cardId: string, note: string) {
  closing.set(cardId, note);
}

// A portal still bubbles through React to the card under it, whose own keys
// would pick an option as the words are typed.
const stop = (e: SyntheticEvent) => e.stopPropagation();

/**
 * Asked when a card is closed. Words left here reach the bot with the close,
 * so it takes one turn instead of two. ⌘Enter closes, Escape goes back.
 */
export function CloseCardDialog({
  cardId,
  onCancel,
  onClose,
}: {
  cardId: string;
  onCancel: () => void;
  onClose: (note: string) => void;
}) {
  const t = useT();
  const [note, setNote] = useState(() => closing.get(cardId) ?? "");
  const box = useRef<HTMLTextAreaElement>(null);

  function done(run: () => void) {
    closing.delete(cardId);
    run();
  }
  const acts = useRef({ cancel: () => {}, close: () => {} });
  acts.current = {
    cancel: () => done(onCancel),
    close: () => done(() => onClose(note.trim())),
  };

  useEffect(() => {
    closing.set(cardId, note);
    const el = box.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight + 2, 240)}px`;
  }, [cardId, note]);

  useEffect(() => {
    box.current?.focus();
  }, []);

  // On the window, before the page: Escape would also close a panel behind.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.isComposing) return;
      const send = e.key === "Enter" && (e.metaKey || e.ctrlKey);
      if (!send && e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      if (e.repeat) return;
      if (send) acts.current.close();
      else acts.current.cancel();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);

  return createPortal(
    <div
      onKeyDown={stop}
      onClick={stop}
      onPointerDown={stop}
      onPaste={stop}
      onDrop={stop}
      onContextMenu={stop}
    >
      <Modal open title={t("closeCard.title")} onClose={() => acts.current.cancel()} closeButton={false}>
        <p className="close-card-sub">{t("closeCard.body")}</p>
        <textarea
          ref={box}
          className="textin close-card-note"
          rows={3}
          enterKeyHint="enter"
          value={note}
          placeholder={t("closeCard.placeholder")}
          aria-label={t("closeCard.placeholder")}
          onChange={(e) => setNote(e.target.value)}
        />
        <div className="actions close-card-actions">
          <button type="button" className="ghost" onClick={() => acts.current.cancel()}>
            {t("common.cancel")}
          </button>
          <button type="button" className="primary" onClick={() => acts.current.close()}>
            {t("common.close")}
            <kbd>⌘↵</kbd>
          </button>
        </div>
      </Modal>
    </div>,
    document.body,
  );
}

/**
 * Asked when Send is pressed with a required question still empty.
 * Going on sends those as no answer. Cancelling goes to the first gap.
 * Escape cancels, ⌘Enter goes on. A confirm has no close button: its
 * buttons are the choice.
 */
export function EmptyRequiredDialog({ onCancel, onSend }: { onCancel: () => void; onSend: () => void }) {
  const t = useT();
  const acts = useRef({ cancel: () => {}, send: () => {} });
  acts.current = { cancel: onCancel, send: onSend };
  const cancelRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    cancelRef.current?.focus();
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.isComposing) return;
      const send = e.key === "Enter" && (e.metaKey || e.ctrlKey);
      if (!send && e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      if (e.repeat) return;
      if (send) acts.current.send();
      else acts.current.cancel();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);

  return createPortal(
    <div
      onKeyDown={stop}
      onClick={stop}
      onPointerDown={stop}
      onPaste={stop}
      onDrop={stop}
      onContextMenu={stop}
    >
      <Modal
        open
        title={t("choice.emptyRequired.title")}
        onClose={() => acts.current.cancel()}
        closeButton={false}
        className="empty-required"
      >
        <p className="close-card-sub">{t("choice.emptyRequired.body")}</p>
        <div className="actions close-card-actions">
          <button type="button" className="ghost" ref={cancelRef} onClick={() => acts.current.cancel()}>
            {t("common.cancel")}
          </button>
          <button type="button" className="primary" onClick={() => acts.current.send()}>
            {t("choice.emptyRequired.go")}
          </button>
        </div>
      </Modal>
    </div>,
    document.body,
  );
}
