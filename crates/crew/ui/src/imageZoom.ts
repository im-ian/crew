/** A picture's zoom in the preview: 1 is fitted to the window. */
export type ZoomView = { scale: number; x: number; y: number };

export const FIT: ZoomView = { scale: 1, x: 0, y: 0 };
export const MIN_SCALE = 1;
export const MAX_SCALE = 8;
/** One press of + or −. */
export const ZOOM_STEP = 1.5;
/** A double click on a fitted picture goes this far in. */
export const DOUBLE_CLICK_SCALE = 2.5;

export type Size = { width: number; height: number };

/**
 * The painted box after a quarter turn. Layout stays the unrotated size, so
 * 90° and 270° swap the axes the pan limits are measured on.
 */
export function turnedSize(layout: Size, quarters: number): Size {
  const q = ((quarters % 4) + 4) % 4;
  if (q % 2 === 0) return layout;
  return { width: layout.height, height: layout.width };
}

export function clampScale(scale: number): number {
  if (!Number.isFinite(scale)) return MIN_SCALE;
  return Math.min(MAX_SCALE, Math.max(MIN_SCALE, scale));
}

/**
 * Keep a zoomed picture over the window: it can move until its edge reaches
 * the window's, and no further. A side that fits stays centred.
 */
export function clampView(view: ZoomView, picture: Size, room: Size): ZoomView {
  const scale = clampScale(view.scale);
  if (scale === MIN_SCALE) return FIT;
  const maxX = Math.max(0, (picture.width * scale - room.width) / 2);
  const maxY = Math.max(0, (picture.height * scale - room.height) / 2);
  return {
    scale,
    x: Math.min(maxX, Math.max(-maxX, view.x)),
    y: Math.min(maxY, Math.max(-maxY, view.y)),
  };
}

/**
 * Zoom by `factor` about `at`, a point measured from the window's centre,
 * so the spot under the pointer stays under it.
 */
export function zoomAt(
  view: ZoomView,
  factor: number,
  at: { x: number; y: number },
  picture: Size,
  room: Size,
): ZoomView {
  const scale = clampScale(view.scale * factor);
  const k = scale / view.scale;
  return clampView(
    { scale, x: at.x - (at.x - view.x) * k, y: at.y - (at.y - view.y) * k },
    picture,
    room,
  );
}

/** A trackpad pinch or a ⌘-scroll arrives as wheel steps; this is one step's zoom. */
export function wheelFactor(deltaY: number): number {
  return Math.exp(-deltaY * 0.01);
}

/** What a key does to an open picture, or null when it is not a zoom key. */
export function zoomKey(e: {
  key: string;
  metaKey?: boolean;
  ctrlKey?: boolean;
  altKey?: boolean;
}): "in" | "out" | "fit" | null {
  if (e.altKey) return null;
  if (e.key === "+" || e.key === "=") return "in";
  if (e.key === "-" || e.key === "_") return "out";
  if (e.key === "0") return "fit";
  return null;
}

/** Two fingers on the screen: how far apart, and the spot between them (from the window's centre). */
export type PinchPair = { dist: number; mid: { x: number; y: number } };

/**
 * A two-finger pinch on a touch screen. The scale follows the fingers'
 * spread, and the spot of the picture that was between them when they came
 * down stays between them, so moving both fingers also moves the picture.
 */
export function pinchView(
  from: ZoomView,
  start: PinchPair,
  now: PinchPair,
  picture: Size,
  room: Size,
): ZoomView {
  if (!(start.dist > 0) || !(now.dist > 0)) return clampView(from, picture, room);
  const scale = clampScale(from.scale * (now.dist / start.dist));
  // The picture's own point under the fingers at the start, unscaled.
  const u = (start.mid.x - from.x) / from.scale;
  const v = (start.mid.y - from.y) / from.scale;
  return clampView({ scale, x: now.mid.x - u * scale, y: now.mid.y - v * scale }, picture, room);
}

/**
 * Where a WebKit pinch happened. A trackpad's gesture event may carry no
 * client point (iOS never does), and a NaN would wipe the picture's
 * transform, so it falls back to the last known pointer spot.
 */
export function gesturePoint(
  e: { clientX?: number; clientY?: number },
  fallback: { x: number; y: number },
): { x: number; y: number } {
  const x = e.clientX;
  const y = e.clientY;
  if (typeof x === "number" && typeof y === "number" && Number.isFinite(x) && Number.isFinite(y)) {
    return { x, y };
  }
  return fallback;
}

/** One finger lifted off the picture: when and where. */
export type Tap = { t: number; x: number; y: number };

/** A second tap this soon and this close to the first is a double tap. */
export const DOUBLE_TAP_MS = 320;
export const DOUBLE_TAP_PX = 32;

/**
 * iOS Safari sends no `dblclick` for a finger, so the preview counts the two
 * taps itself.
 */
export function isDoubleTap(prev: Tap | null, now: Tap): boolean {
  if (!prev) return false;
  const gap = now.t - prev.t;
  if (!(gap >= 0 && gap <= DOUBLE_TAP_MS)) return false;
  return Math.hypot(now.x - prev.x, now.y - prev.y) <= DOUBLE_TAP_PX;
}

/** Two fingers on a small picture opens it big once they have spread this far (px) from where they began. */
export const PINCH_OPEN_PX = 14;

export function pinchOpens(startDist: number, nowDist: number): boolean {
  if (!(startDist > 0) || !Number.isFinite(nowDist)) return false;
  return nowDist - startDist >= PINCH_OPEN_PX;
}

/** Past this overshoot a finger's pull is damped: the picture follows it this much. */
export const RUBBER = 0.35;

/**
 * A zoomed picture dragged by a finger. Inside the limits it follows the
 * finger one to one; past an edge it follows at a fraction, so the picture
 * can be pulled off its bounds a little and is let back when the finger lifts
 * (`clampView` is the spot it returns to).
 */
export function rubberView(view: ZoomView, picture: Size, room: Size): ZoomView {
  const scale = clampScale(view.scale);
  if (scale === MIN_SCALE) return FIT;
  const maxX = Math.max(0, (picture.width * scale - room.width) / 2);
  const maxY = Math.max(0, (picture.height * scale - room.height) / 2);
  const soft = (v: number, max: number) =>
    v > max ? max + (v - max) * RUBBER : v < -max ? -max + (v + max) * RUBBER : v;
  return { scale, x: soft(view.x, maxX), y: soft(view.y, maxY) };
}

/** Swiping a fitted picture down this far (px) closes the preview. */
export const PULL_CLOSE_PX = 110;
/** A finger that moved this far (px) is a drag, not a tap. */
export const TAP_SLOP_PX = 10;

/** How a one-finger drag on a fitted picture reads once it has moved a little. */
export function pullKind(dx: number, dy: number): "pull" | "side" | null {
  if (Math.hypot(dx, dy) <= TAP_SLOP_PX) return null;
  return dy > 0 && Math.abs(dy) > Math.abs(dx) ? "pull" : "side";
}
