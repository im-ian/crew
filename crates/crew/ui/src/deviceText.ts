/**
 * A phone or tablet browser's own text settings. They live in this browser and
 * are never sent to the PC.
 *
 * Text size is the device's alone: the first size read from the PC is kept once,
 * so an update changes nothing on a phone already in use. The other three follow
 * the PC together, until the switch is turned off. Turned off, they start from
 * what the PC had then; turned on again, the device's values are kept for later.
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

const FOLLOW_KEY = "crew.device.follow-pc";

export type TextField = keyof typeof FIELDS;
/** What this device keeps. `follow` is the switch: the PC's three, not these. */
export type DeviceText = Partial<Record<TextField, number>> & { follow: boolean };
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
  const own: DeviceText = { follow: read(FOLLOW_KEY) !== "0" };
  for (const field of Object.keys(FIELDS) as TextField[]) {
    const { key, spec } = FIELDS[field];
    const n = commitMetric(read(key) ?? "", spec);
    if (n != null) own[field] = n;
  }
  return own;
}

function write(key: string, text: string) {
  try {
    localStorage.setItem(key, text);
    unsaved.delete(key);
  } catch {
    unsaved.set(key, text);
  }
}

export function writeDeviceText(field: TextField, value: number) {
  const { key, spec } = FIELDS[field];
  write(key, formatMetric(value, spec.step));
}

export function writeFollow(follow: boolean) {
  write(FOLLOW_KEY, follow ? "1" : "0");
}

type FromPc = { fontSize?: string; letterSpacing?: string; lineHeight?: string; fontWeight?: string };

const fromPc = (pc: FromPc | null): ShownText => ({
  fontSize: fontPxOf(pc?.fontSize),
  letterSpacing: trackingOf(pc?.letterSpacing),
  lineHeight: leadingOf(pc?.lineHeight),
  fontWeight: weightOf(pc?.fontWeight),
});

/**
 * Keep the PC's value for what this device now owns and has no value for: the
 * size, and the other three while the switch is off. An empty size means the
 * PC has not told its settings yet.
 */
export function seedDeviceText(pc: FromPc | null) {
  if (!pc?.fontSize?.trim()) return;
  const own = readDeviceText();
  const theirs = fromPc(pc);
  for (const field of Object.keys(FIELDS) as TextField[]) {
    if (own[field] == null && (field === "fontSize" || !own.follow)) writeDeviceText(field, theirs[field]);
  }
}

export function shownText(own: DeviceText, pc: FromPc | null): ShownText {
  const theirs = fromPc(pc);
  const mine = (field: TextField) => (own.follow ? theirs[field] : (own[field] ?? theirs[field]));
  return {
    fontSize: own.fontSize ?? theirs.fontSize,
    letterSpacing: mine("letterSpacing"),
    lineHeight: mine("lineHeight"),
    fontWeight: mine("fontWeight"),
  };
}

export function applyText(text: ShownText) {
  applyFontSize(text.fontSize);
  applyTracking(text.letterSpacing);
  applyLeading(text.lineHeight);
  applyWeight(text.fontWeight);
}
