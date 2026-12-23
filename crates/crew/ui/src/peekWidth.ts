/**
 * Narrowest panel whose text still reads, before the side safe area.
 * A landscape status bar sits inside the panel (`--safe-right`), so the
 * border box is this plus that inset. The same 360 is the minimum of
 * `--peek-w` in styles.css.
 */
export const PEEK_MIN = 360;

/** The thread keeps at least this much: beside a dragged panel, and in each half a chip splits it into. */
export const THREAD_MIN = 280;

/** Largest share of the chat column the side chat may take. */
const PEEK_SHARE = 0.7;

/** `side` sits beside the chat. `cover` lays over the chat. `screen` covers the window. */
export type PeekLayout = "side" | "cover" | "screen";

/** The panel's border box: the readable floor, plus a side safe area that would otherwise eat it. */
export function peekFloor(safeX = 0): number {
  const safe = Number.isFinite(safeX) && safeX > 0 ? Math.round(safeX) : 0;
  return PEEK_MIN + safe;
}

export function peekMax(mainW: number, safeX = 0): number {
  const floor = peekFloor(safeX);
  if (!Number.isFinite(mainW) || mainW <= 0) return floor;
  const cap = Math.min(
    Math.floor(mainW - THREAD_MIN),
    Math.floor(mainW * PEEK_SHARE),
  );
  return Math.max(floor, cap);
}

export function clampPeek(px: number, mainW: number, safeX = 0): number {
  const floor = peekFloor(safeX);
  const n = Number.isFinite(px) ? Math.round(px) : floor;
  return Math.min(peekMax(mainW, safeX), Math.max(floor, n));
}

/**
 * Whether the panel can sit beside the chat. A column that cannot keep the
 * floor and the thread's 280px covers the chat instead of shrinking either,
 * and a column narrower than the panel itself covers the window.
 * An unmeasured column (0) stays `side` until the first width arrives.
 */
export function peekLayout(mainW: number, safeX = 0): PeekLayout {
  if (!Number.isFinite(mainW) || mainW <= 0) return "side";
  const need = peekFloor(safeX);
  if (mainW < need) return "screen";
  if (mainW < need + THREAD_MIN) return "cover";
  return "side";
}
