import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { createPortal } from "react-dom";
import { useT } from "../LocaleContext";
import { copyText } from "./CopyButton";
import type { ComposerHandle } from "./Composer";
import { BookOpen, Copy, Reply } from "../icons";
import { useMobile } from "../mobile";
import { placeBar, placePhone, rangeVisible, readSelection, type SelectRead } from "../selectQuote";

const SCROLL_HOLD = 140;

type Props = {
  composerRef: RefObject<ComposerHandle | null>;
};

/**
 * Reply, explain, and copy for a drag in the chat. Its own state, so a
 * selection does not draw the thread again. The words are remembered here:
 * a phone can drop the selection the moment a button is pressed.
 */
export function SelectToolbar({ composerRef }: Props) {
  const t = useT();
  const phone = useMobile();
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
  const [tick, setTick] = useState(0);

  function hide() {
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
      dragInThread.current = inThread;
      if (!inThread) {
        if (offerRef.current) hide();
        return;
      }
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
    function onSelect() {
      // Still dragging: the bar waits for the pointer to come up.
      if (dragInThread.current) return;
      const sel = document.getSelection();
      if (!sel || sel.isCollapsed) {
        if (offerRef.current) hide();
        return;
      }
      // A double-click selects the word after pointerup. Read it then.
      showFromSelection();
    }
    function onKey(e: KeyboardEvent) {
      if (!offerRef.current || e.isComposing) return;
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
    document.addEventListener("selectionchange", onSelect);
    document.addEventListener("scroll", onScroll, true);
    const onResize = () => setTick((n) => n + 1);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("resize", onResize);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      document.removeEventListener("pointerup", onPointerUp, true);
      document.removeEventListener("selectionchange", onSelect);
      document.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("resize", onResize);
      window.clearTimeout(scrollTimer.current);
    };
  }, []);

  useLayoutEffect(() => {
    if (!offer || hidden) return;
    const bar = barRef.current;
    const range = rangeRef.current;
    if (!bar || !range) return;
    const anchor = elOfRange(range);
    const paneEl = anchor?.closest("section[data-slot]") ?? anchor?.closest(".thread");
    const box = document.querySelector(".chat-split > form.composer .composer-box");
    const phoneBox = phone && box ? box.getBoundingClientRect() : null;
    const limit = phoneBox
      ? Math.min(phoneBox.width || window.innerWidth, window.innerWidth)
      : (paneEl?.getBoundingClientRect().width ?? window.innerWidth);
    const room = Math.max(0, limit - 16);
    // Measure after the cap, so a wrapped phone row is placed at its real height.
    if (room > 0) bar.style.maxWidth = `${room}px`;
    const size = { width: bar.offsetWidth, height: bar.offsetHeight };
    const next = phoneBox ? placePhone(phoneBox, size, window.innerWidth) : placeOverRange(range, size);
    setPos((cur) =>
      cur && cur.left === next.left && cur.top === next.top && cur.maxWidth === room
        ? cur
        : { left: next.left, top: next.top, maxWidth: room },
    );
  }, [offer, hidden, phone, tick]);

  function placeOverRange(range: Range, size: { width: number; height: number }) {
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
    const pane =
      elOfRange(range)?.closest("section[data-slot]")?.getBoundingClientRect() ??
      elOfRange(range)?.closest(".thread")?.getBoundingClientRect() ??
      new DOMRect(0, 0, window.innerWidth, window.innerHeight);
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
