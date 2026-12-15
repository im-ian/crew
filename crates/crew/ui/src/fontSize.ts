/**
 * How chat text reads: the bubbles, the code in them, and the message box.
 * The rest of the window keeps its sizes, since its rows and buttons are
 * laid out in fixed pixels; ⌘+ and ⌘− (`appZoom.ts`) grow all of it.
 * The two multiply: zoom scales the pixels this size is set in.
 *
 * Weight is the exception: headings, buttons, and every other set weight
 * move by the same step as the body, so a heavier body stays lighter than
 * they are. At 400 that step is zero and the window looks as it does today.
 *
 * A saved step from the old picker (`small` … `larger`) is read as its px.
 */

const SIZE_KEY = "crew.font-size";
const TRACK_KEY = "crew.letter-spacing";
const LEAD_KEY = "crew.line-height";
const WEIGHT_KEY = "crew.font-weight";

export type Metric = { min: number; max: number; step: number; base: number };

/** Body text in px. 15px is `--text-xl`, the size chat opens at. */
export const FONT_PX: Metric = { min: 11, max: 24, step: 0.5, base: 15 };
/** Extra space between letters, in em. 0 is the face's own spacing. */
export const TRACKING: Metric = { min: -0.05, max: 0.1, step: 0.01, base: 0 };
/**
 * Line height as a multiplier of the font size. 1.5 is the chat bubble's
 * own line height; the composer keeps 1.4 until this is set to something else.
 */
export const LEADING: Metric = { min: 1.2, max: 2, step: 0.05, base: 1.5 };
/**
 * Body weight. 400 is Regular. 500 and 600 are Medium and Semibold.
 * 300 is not a step: the system Korean face draws Light the same as Regular,
 * so a saved 300 snaps back to 400.
 */
export const WEIGHT: Metric = { min: 400, max: 600, step: 100, base: 400 };

const NAMED_PX: Record<string, number> = { small: 13, default: 15, large: 17, larger: 19 };

type Root = { style: Pick<CSSStyleDeclaration, "setProperty" | "removeProperty"> };

/** 100 → none, a half-pixel → one, the hundredths → two. Trailing zeros go. */
function decimalsOf(step: number): number {
  if (step >= 1) return 0;
  return step >= 0.5 ? 1 : 2;
}

/** One decimal for half-pixels, two for the hundredths. Trailing zeros go. */
export function formatMetric(n: number, step: number): string {
  return n.toFixed(decimalsOf(step)).replace(/(\.\d*?)0+$/, "$1").replace(/\.$/, "");
}

/** Pull a number onto the nearest step inside the range. */
export function snapMetric(n: number, min: number, max: number, step: number): number {
  const clamped = Math.min(max, Math.max(min, n));
  const steps = Math.round((clamped - min) / step);
  return Number((min + steps * step).toFixed(decimalsOf(step)));
}

/**
 * What a typed field commits. Anything that is not a number is null, so the
 * field goes back and nothing is stored. A number past the range snaps in.
 */
export function commitMetric(raw: string, spec: Metric): number | null {
  const text = raw.trim().replace(/,/g, ".");
  if (!/^[+-]?(?:\d+\.?\d*|\.\d+)$/.test(text)) return null;
  const n = Number(text);
  if (!Number.isFinite(n)) return null;
  return snapMetric(n, spec.min, spec.max, spec.step);
}

function metricOf(stored: string | null | undefined, spec: Metric): number {
  if (stored == null) return spec.base;
  const text = stored.trim();
  if (text === "") return spec.base;
  const n = Number(text);
  if (!Number.isFinite(n)) return spec.base;
  return snapMetric(n, spec.min, spec.max, spec.step);
}

/** Px for a stored size: a named step, a number, or 15 when it is missing. */
export function fontPxOf(stored: string | null | undefined): number {
  if (stored == null) return FONT_PX.base;
  const text = stored.trim();
  if (text === "") return FONT_PX.base;
  const named = NAMED_PX[text];
  if (named != null) return named;
  return metricOf(text, FONT_PX);
}

export function trackingOf(stored: string | null | undefined): number {
  return metricOf(stored, TRACKING);
}

export function leadingOf(stored: string | null | undefined): number {
  return metricOf(stored, LEADING);
}

export function weightOf(stored: string | null | undefined): number {
  return metricOf(stored, WEIGHT);
}

/** The factor chat text is multiplied by, read in CSS as `--chat-scale`. */
export function fontScale(px: number): number {
  return px / FONT_PX.base;
}

export function applyFontSize(px: number, root: Root = document.documentElement) {
  if (px === FONT_PX.base) root.style.removeProperty("--chat-scale");
  else root.style.setProperty("--chat-scale", String(fontScale(px)));
}

export function applyTracking(em: number, root: Root = document.documentElement) {
  if (em === TRACKING.base) root.style.removeProperty("--chat-tracking");
  else root.style.setProperty("--chat-tracking", `${formatMetric(em, TRACKING.step)}em`);
}

export function applyLeading(leading: number, root: Root = document.documentElement) {
  if (leading === LEADING.base) root.style.removeProperty("--chat-leading");
  else root.style.setProperty("--chat-leading", formatMetric(leading, LEADING.step));
}

/** How far the body sits from 400. The stylesheet adds it to every set weight. */
export function applyWeight(weight: number, root: Root = document.documentElement) {
  if (weight === WEIGHT.base) root.style.removeProperty("--weight-shift");
  else root.style.setProperty("--weight-shift", String(weight - WEIGHT.base));
}

function readKey(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function writeKey(key: string, value: string | null) {
  try {
    if (value == null) localStorage.removeItem(key);
    else localStorage.setItem(key, value);
  } catch {
    /* private mode */
  }
}

export function loadFontSize(): number {
  const raw = readKey(SIZE_KEY);
  const px = fontPxOf(raw);
  // The old picker stored a name. Keep the px it meant, so the next save is a number.
  if (raw != null && NAMED_PX[raw.trim()] != null) {
    writeKey(SIZE_KEY, px === FONT_PX.base ? null : formatMetric(px, FONT_PX.step));
  }
  return px;
}

export function loadTracking(): number {
  return trackingOf(readKey(TRACK_KEY));
}

export function loadLeading(): number {
  return leadingOf(readKey(LEAD_KEY));
}

export function loadWeight(): number {
  return weightOf(readKey(WEIGHT_KEY));
}

export function saveFontSize(px: number) {
  writeKey(SIZE_KEY, px === FONT_PX.base ? null : formatMetric(px, FONT_PX.step));
}

export function saveTracking(em: number) {
  writeKey(TRACK_KEY, em === TRACKING.base ? null : formatMetric(em, TRACKING.step));
}

export function saveLeading(leading: number) {
  writeKey(LEAD_KEY, leading === LEADING.base ? null : formatMetric(leading, LEADING.step));
}

export function saveWeight(weight: number) {
  writeKey(WEIGHT_KEY, weight === WEIGHT.base ? null : formatMetric(weight, WEIGHT.step));
}

/** What the laptop tells the daemon: always the number, so a phone can read it. */
export function storedFontSize(): string {
  return formatMetric(loadFontSize(), FONT_PX.step);
}

export function storedTracking(): string {
  return formatMetric(loadTracking(), TRACKING.step);
}

export function storedLeading(): string {
  return formatMetric(loadLeading(), LEADING.step);
}

export function storedWeight(): string {
  return formatMetric(loadWeight(), WEIGHT.step);
}
