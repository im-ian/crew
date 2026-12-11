import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
} from "react";
import { useT } from "../LocaleContext";
import { usePaneWidth } from "../paneWidth";
import { clampPeek, PEEK_MIN, peekMax } from "../peekWidth";

/**
 * The panel beside the chat: a side chat between two bots, or a file. It
 * sits on the right of `main`, which keeps room for it through `--peek-w`,
 * and its left edge drags to widen it. The width the user drags to is kept
 * for the bot whose chat it sits beside (`PaneWidthContext`), so another chat,
 * another file or a narrower window gives it back, until the panel is closed.
 */
export function SidePane({
  labelledBy,
  focusKey,
  className,
  onKeyDown,
  children,
}: {
  labelledBy: string;
  /** Takes the focus when this changes, so Escape and the keys reach the panel. */
  focusKey: string;
  className?: string;
  /** Keys pressed anywhere in the panel, before they reach the app. */
  onKeyDown?: (e: ReactKeyboardEvent<HTMLDivElement>) => void;
  children: ReactNode;
}) {
  const t = useT();
  const roomRef = useRef<HTMLDivElement>(null);
  const kept = usePaneWidth();
  const [preferred, setPreferred] = useState<number | null>(kept?.width ?? null);
  // What a drag is at now, so letting go keeps that and not an older render's.
  const latest = useRef(preferred);
  latest.current = preferred;
  // The panel can stay while the chat beside it changes (a group pane moving
  // between two leads): it then takes the new bot's width.
  const keptBot = kept?.bot;
  useLayoutEffect(() => {
    setPreferred(kept?.width ?? null);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [keptBot]);
  const [mainW, setMainW] = useState(0);
  const [boxW, setBoxW] = useState(PEEK_MIN);
  const drag = useRef<{ startX: number; startW: number } | null>(null);
  const shown = preferred == null || mainW <= 0 ? null : clampPeek(preferred, mainW);

  function peekMain(): HTMLElement | null {
    const main = roomRef.current?.closest("main");
    return main instanceof HTMLElement ? main : null;
  }

  useLayoutEffect(() => {
    const room = roomRef.current;
    const main = peekMain();
    if (!room || !main) return;
    const apply = () => {
      setMainW(main.clientWidth);
      const w = Math.round(room.getBoundingClientRect().width);
      if (w > 0) setBoxW(w);
    };
    apply();
    const ro = new ResizeObserver(apply);
    ro.observe(main);
    return () => ro.disconnect();
  }, []);

  useLayoutEffect(() => {
    const main = peekMain();
    if (!main) return;
    if (shown == null) main.style.removeProperty("--peek-w");
    else main.style.setProperty("--peek-w", `${shown}px`);
    return () => {
      main.style.removeProperty("--peek-w");
    };
  }, [shown]);

  useEffect(() => {
    return () => document.documentElement.classList.remove("peek-resizing");
  }, []);

  useEffect(() => {
    roomRef.current?.focus();
  }, [focusKey]);

  /** `keep: false` while a drag goes on: it is kept once, when it ends. */
  function setWidth(next: number | null, keep = true) {
    if (next == null) {
      setPreferred(null);
      latest.current = null;
      if (keep) kept?.set(null);
      return;
    }
    const main = peekMain()?.clientWidth ?? mainW;
    const px = clampPeek(next, main);
    setPreferred(px);
    latest.current = px;
    if (keep) kept?.set(px);
  }

  function onResizePointerDown(e: ReactPointerEvent<HTMLDivElement>) {
    if (e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    e.currentTarget.setPointerCapture(e.pointerId);
    const startW = shown ?? roomRef.current?.getBoundingClientRect().width ?? PEEK_MIN;
    drag.current = { startX: e.clientX, startW };
    document.documentElement.classList.add("peek-resizing");
  }

  function onResizePointerMove(e: ReactPointerEvent<HTMLDivElement>) {
    const current = drag.current;
    if (!current) return;
    // The panel sits on the right, so dragging left widens it.
    setWidth(current.startW - (e.clientX - current.startX), false);
  }

  function onResizePointerUp(e: ReactPointerEvent<HTMLDivElement>) {
    if (!drag.current) return;
    drag.current = null;
    document.documentElement.classList.remove("peek-resizing");
    kept?.set(latest.current);
    try {
      e.currentTarget.releasePointerCapture(e.pointerId);
    } catch {
      /* already released */
    }
  }

  function onResizeKeyDown(e: ReactKeyboardEvent<HTMLDivElement>) {
    const step = e.shiftKey ? 32 : 16;
    const base = shown ?? roomRef.current?.getBoundingClientRect().width ?? boxW;
    if (e.key === "ArrowLeft") {
      e.preventDefault();
      setWidth(base + step);
    } else if (e.key === "ArrowRight") {
      e.preventDefault();
      setWidth(base - step);
    } else if (e.key === "Home") {
      e.preventDefault();
      setWidth(PEEK_MIN);
    } else if (e.key === "End") {
      e.preventDefault();
      const main = peekMain()?.clientWidth ?? mainW;
      setWidth(peekMax(main));
    } else if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      setWidth(null);
    }
  }

  return (
    <div
      ref={roomRef}
      className={"peek-room" + (className ? " " + className : "")}
      role="complementary"
      aria-labelledby={labelledBy}
      tabIndex={-1}
      onKeyDown={onKeyDown}
    >
      {children}
      <div
        className="peek-resize"
        role="separator"
        aria-orientation="vertical"
        aria-label={t("thread.peekResize")}
        aria-valuemin={PEEK_MIN}
        aria-valuemax={peekMax(mainW)}
        aria-valuenow={Math.round(shown ?? boxW)}
        tabIndex={0}
        onPointerDown={onResizePointerDown}
        onPointerMove={onResizePointerMove}
        onPointerUp={onResizePointerUp}
        onPointerCancel={onResizePointerUp}
        onDoubleClick={() => setWidth(null)}
        onKeyDown={onResizeKeyDown}
      />
    </div>
  );
}
