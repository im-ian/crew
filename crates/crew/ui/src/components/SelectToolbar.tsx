import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { createPortal } from "react-dom";
import { useT } from "../LocaleContext";
import { copyText } from "./CopyButton";
import type { ComposerHandle } from "./Composer";
import { BookOpen, Copy, Reply } from "../icons";
import { useMobile } from "../mobile";
import { paneBox, placeBar, placePhone, rangeVisible, readSelection, type SelectRead } from "../selectQuote";
import { isTypingTarget, shortcutId } from "../shortcuts";
import { isTypeToQuoteKey, typeToQuoteBlocked } from "../typeToQuote";
import { isWeb } from "../web";

const SCROLL_HOLD = 140;

type Props = {
  composerRef: RefObject<ComposerHandle | null>;
  /** Off until this window's setting says a typed letter quotes the selection. */
  typeToQuote?: boolean;
};

/**
 * Reply, explain, and copy for a drag in the chat. Its own state, so a
 * selection does not draw the thread again. The words are remembered here:
 * a phone can drop the selection the moment a button is pressed.
 */
export function SelectToolbar({ composerRef, typeToQuote = false }: Props) {
  const t = useT();
  const phone = useMobile();
  const phoneRef = useRef(phone);
  phoneRef.current = phone;
  const typeToQuoteRef = useRef(typeToQuote);
  typeToQuoteRef.current = typeToQuote;
  const [offer, setOffer] = useState<SelectRead | null>(null);
  const [hidden, setHidden] = useState(false);
  const [pos, setPos] = useState<{ left: number; top: number; maxWidth: number } | null>(null);
  const offerRef = useRef(offer);
  offerRef.current = offer;
  const hiddenRef = useRef(hidden);
  hiddenRef.current = hidden;
  const rangeRef = useRef<Range | null>(null);
  const barRef = useRef<HTMLDivElement>(null);
  const dragInThread = useRef(false);
  const scrollTimer = useRef(0);
  const readFrame = useRef(0);
  const [tick, setTick] = useState(0);

  function hide() {
    cancelAnimationFrame(readFrame.current);
    readFrame.current = 0;
    rangeRef.current = null;
    hiddenRef.current = false;
    setOffer(null);
    setHidden(false);
    setPos(null);
  }

  function showFromSelection() {
    const sel = document.getSelection();
    const read = readSelection(sel);
    if (!read || !sel || sel.rangeCount === 0) {
      hide();
      return;
    }
    rangeRef.current = sel.getRangeAt(0).cloneRange();
    hiddenRef.current = false;
    setHidden(false);
    setOffer(read);
  }

  useEffect(() => {
    function onPointerDown(e: PointerEvent) {
      const bar = barRef.current;
      if (bar && e.target instanceof Node && bar.contains(e.target)) {
        if (e.pointerType !== "touch") e.preventDefault();
        return;
      }
      const inThread =
        e.target instanceof Element &&
        !!e.target.closest(".thread") &&
        !e.target.closest(".composer");
      // A phone's bar sits above the composer, over no words: a finger there
      // need not wait to lift, and the bar stays while the range changes.
      const follow = phoneRef.current && e.pointerType === "touch";
      dragInThread.current = inThread && !follow;
      if (!inThread) {
        if (offerRef.current) hide();
        return;
      }
      if (follow) return;
      if (offerRef.current && !hiddenRef.current) {
        hiddenRef.current = true;
        setHidden(true);
      }
    }
    function onPointerUp() {
      const drag = dragInThread.current;
      dragInThread.current = false;
      if (!drag) return;
      queueMicrotask(showFromSelection);
    }
    function onPointerCancel() {
      const drag = dragInThread.current;
      dragInThread.current = false;
      if (!drag) return;
      // A scroll that took the finger sends its first event after this, and
      // that one restarts the wait, so the bar does not flash in between.
      if (offerRef.current) {
        window.clearTimeout(scrollTimer.current);
        scrollTimer.current = window.setTimeout(showFromSelection, SCROLL_HOLD);
      } else {
        showFromSelection();
      }
    }
    function onSelect() {
      // Still dragging: the bar waits for the pointer to come up.
      if (dragInThread.current) return;
      const sel = document.getSelection();
      if (!sel || sel.isCollapsed) {
        if (offerRef.current) hide();
        return;
      }
      // A double-click selects the word after pointerup. Read it then.
      if (!phoneRef.current) {
        showFromSelection();
        return;
      }
      // A selection handle reports many times a frame, and reading walks the
      // messages: once per frame is enough.
      if (readFrame.current) return;
      readFrame.current = requestAnimationFrame(() => {
        readFrame.current = 0;
        showFromSelection();
      });
    }
    function takeTypeToQuote(e: KeyboardEvent): boolean {
      // The phone site has neither the switch nor this. A letter is not inserted
      // here: focus moves during keydown so the browser and the IME type it.
      if (!typeToQuoteRef.current || isWeb() || e.repeat) return false;
      const cur = offerRef.current;
      if (!cur?.reply) return false;
      if (!isTypeToQuoteKey(e) || shortcutId(e, false)) return false;
      if (isTypingTarget(e.target)) return false;
      if (e.target instanceof Element && e.target.closest(".choice-card")) return false;
      // The file pane sits beside the chat, so an open pane still quotes.
      // A key that landed inside it stays with the file, find shortcuts included.
      if (e.target instanceof Element && e.target.closest(".file-view")) return false;
      if (typeToQuoteBlocked()) return false;
      const handle = composerRef.current;
      if (!handle) return false;
      handle.focus();
      handle.replyTo({ ...cur.reply, text: cur.text, partial: true }, { focus: false });
      hide();
      return true;
    }
    function onKey(e: KeyboardEvent) {
      if (!offerRef.current) return;
      if (takeTypeToQuote(e)) return;
      if (e.isComposing) return;
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        e.stopImmediatePropagation();
        hide();
        return;
      }
      const bar = barRef.current;
      if (!bar || hiddenRef.current || !bar.contains(document.activeElement)) return;
      if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
      const buttons = [...bar.querySelectorAll<HTMLButtonElement>(".select-btn")];
      const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
      if (at < 0) return;
      e.preventDefault();
      e.stopPropagation();
      const next = buttons[at + (e.key === "ArrowRight" ? 1 : -1)];
      next?.focus();
    }
    function onScroll(e: Event) {
      if (!offerRef.current) return;
      const target = e.target;
      if (!(target instanceof Element) || !target.closest(".thread")) return;
      if (phoneRef.current) {
        // The phone bar does not move with the words. Only words that left go.
        const range = rangeRef.current;
        const thread = target.closest(".thread");
        const gone = !range || !thread || !rangeVisible(range, thread.getBoundingClientRect());
        hiddenRef.current = gone;
        setHidden(gone);
        return;
      }
      if (!hiddenRef.current) {
        hiddenRef.current = true;
        setHidden(true);
      }
      window.clearTimeout(scrollTimer.current);
      scrollTimer.current = window.setTimeout(() => {
        const range = rangeRef.current;
        const thread = target.closest(".thread");
        if (!range || !thread) {
          hide();
          return;
        }
        if (!rangeVisible(range, thread.getBoundingClientRect())) return;
        hiddenRef.current = false;
        setHidden(false);
      }, SCROLL_HOLD);
    }
    document.addEventListener("pointerdown", onPointerDown, true);
    document.addEventListener("pointerup", onPointerUp, true);
    document.addEventListener("pointercancel", onPointerCancel, true);
    document.addEventListener("selectionchange", onSelect);
    document.addEventListener("scroll", onScroll, true);
    const onResize = () => setTick((n) => n + 1);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("resize", onResize);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      document.removeEventListener("pointerup", onPointerUp, true);
      document.removeEventListener("pointercancel", onPointerCancel, true);
      document.removeEventListener("selectionchange", onSelect);
      document.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("resize", onResize);
      window.clearTimeout(scrollTimer.current);
      cancelAnimationFrame(readFrame.current);
    };
  }, []);

  useLayoutEffect(() => {
    if (!offer || hidden) return;
    const bar = barRef.current;
    const range = rangeRef.current;
    if (!bar || !range) return;
    const pane = paneBox(elOfRange(range));
    const box = document.querySelector(".chat-split > form.composer .composer-box");
    const phoneBox = phone && box ? box.getBoundingClientRect() : null;
    const limit = phoneBox
      ? Math.min(phoneBox.width || window.innerWidth, window.innerWidth)
      : pane.right - pane.left;
    const room = Math.max(0, limit - 16);
    // Measure after the cap, so a wrapped phone row is placed at its real height.
    if (room > 0) bar.style.maxWidth = `${room}px`;
    const size = { width: bar.offsetWidth, height: bar.offsetHeight };
    const next = phoneBox ? placePhone(phoneBox, size, window.innerWidth) : placeOverRange(range, pane, size);
    setPos((cur) =>
      cur && cur.left === next.left && cur.top === next.top && cur.maxWidth === room
        ? cur
        : { left: next.left, top: next.top, maxWidth: room },
    );
  }, [offer, hidden, phone, tick]);

  function placeOverRange(
    range: Range,
    pane: { left: number; top: number; right: number; bottom: number },
    size: { width: number; height: number },
  ) {
    const rects = [...range.getClientRects()].filter((r) => r.width > 0 || r.height > 0);
    const first = rects[0];
    const sel = first
      ? {
          left: Math.min(...rects.map((r) => r.left)),
          right: Math.max(...rects.map((r) => r.right)),
          top: first.top,
          bottom: rects[rects.length - 1].bottom,
        }
      : range.getBoundingClientRect();
    return placeBar(sel, pane, size);
  }

  function reply() {
    const cur = offerRef.current;
    if (!cur?.reply) return;
    composerRef.current?.replyTo({ ...cur.reply, text: cur.text, partial: true });
    hide();
  }

  function explain() {
    const cur = offerRef.current;
    if (!cur?.reply) return;
    composerRef.current?.replyTo({ ...cur.reply, text: cur.text, partial: true });
    composerRef.current?.appendText(t("select.explainAsk"));
    hide();
  }

  function copy() {
    const cur = offerRef.current;
    if (!cur) return;
    void copyText(cur.text);
    hide();
  }

  if (!offer) return null;
  const buttons = (
    <>
      {offer.reply ? (
        <button type="button" className="select-btn is-reply" onClick={reply}>
          <Reply size={15} />
          {t("thread.reply")}
        </button>
      ) : null}
      {offer.explain ? (
        <button type="button" className="select-btn" onClick={explain}>
          <BookOpen size={15} />
          {t("select.explain")}
        </button>
      ) : null}
      <button type="button" className="select-btn" onClick={copy}>
        <Copy size={15} />
        {t("common.copy")}
      </button>
    </>
  );
  return createPortal(
    <div
      ref={barRef}
      className={"select-toolbar " + (phone ? "is-phone" : "is-pc") + (hidden ? " is-hidden" : "")}
      role="toolbar"
      aria-label={t("select.toolbar")}
      hidden={hidden}
      style={
        pos
          ? { left: pos.left, top: pos.top, ...(pos.maxWidth > 0 ? { maxWidth: pos.maxWidth } : {}) }
          : { left: -9999, top: 0 }
      }
    >
      {buttons}
      {offer.cross ? <p className="select-note">{t("select.cross")}</p> : null}
    </div>,
    document.body,
  );
}

function elOfRange(range: Range): Element | null {
  const node = range.startContainer;
  return node instanceof Element ? node : node.parentElement;
}
