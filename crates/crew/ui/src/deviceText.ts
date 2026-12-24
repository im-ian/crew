/**
 * A phone or tablet browser's own text settings. They live in this browser and
 * are never sent to the PC.
 *
 * Text size is the device's alone: the first size read from the PC is kept once,
 * so an update changes nothing on a phone already in use. The other three follow
 * the PC until they are changed here.
 */
import {
  applyFontSize,
  applyLeading,
  applyTracking,
  applyWeight,
  commitMetric,
  FONT_PX,
  fontPxOf,
  formatMetric,
  LEADING,
  leadingOf,
  TRACKING,
  trackingOf,
  WEIGHT,
  weightOf,
  type Metric,
} from "./fontSize";

const FIELDS = {
  fontSize: { key: "crew.device.font-size", spec: FONT_PX },
  letterSpacing: { key: "crew.device.letter-spacing", spec: TRACKING },
  lineHeight: { key: "crew.device.line-height", spec: LEADING },
  fontWeight: { key: "crew.device.font-weight", spec: WEIGHT },
} satisfies Record<string, { key: string; spec: Metric }>;

export type TextField = keyof typeof FIELDS;
/** What this device set. A field that is missing was never changed here. */
export type DeviceText = Partial<Record<TextField, number>>;
export type ShownText = Record<TextField, number>;

/** What storage refused to take, kept until the page goes. */
const unsaved = new Map<string, string | null>();

function read(key: string): string | null {
  if (unsaved.has(key)) return unsaved.get(key) ?? null;
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

export function readDeviceText(): DeviceText {
  const own: DeviceText = {};
  for (const field of Object.keys(FIELDS) as TextField[]) {
    const { key, spec } = FIELDS[field];
    const n = commitMetric(read(key) ?? "", spec);
    if (n != null) own[field] = n;
  }
  return own;
}

/** Null forgets the field. A default is written out: forgetting would follow the PC. */
export function writeDeviceText(field: TextField, value: number | null) {
  const { key, spec } = FIELDS[field];
  const text = value == null ? null : formatMetric(value, spec.step);
  try {
    if (text == null) localStorage.removeItem(key);
    else localStorage.setItem(key, text);
    unsaved.delete(key);
  } catch {
    unsaved.set(key, text);
  }
}

type FromPc = { fontSize?: string; letterSpacing?: string; lineHeight?: string; fontWeight?: string };

export function shownText(own: DeviceText, pc: FromPc | null): ShownText {
  return {
    fontSize: own.fontSize ?? fontPxOf(pc?.fontSize),
    letterSpacing: own.letterSpacing ?? trackingOf(pc?.letterSpacing),
    lineHeight: own.lineHeight ?? leadingOf(pc?.lineHeight),
    fontWeight: own.fontWeight ?? weightOf(pc?.fontWeight),
  };
}

export function applyText(text: ShownText) {
  applyFontSize(text.fontSize);
  applyTracking(text.letterSpacing);
  applyLeading(text.lineHeight);
  applyWeight(text.fontWeight);
}
