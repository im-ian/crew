import { useSyncExternalStore } from "react";
import { api } from "./api";
import { applyCodeFont, applyFont, loadCodeFont, loadFont } from "./fontPref";
import { applyText, readDeviceText, shownText, writeDeviceText, type DeviceText, type TextField } from "./deviceText";
import { fontPxOf, storedFontSize, storedLeading, storedTracking, storedWeight } from "./fontSize";
import { getPairState, isWeb, subscribePair } from "./web";

/**
 * How the laptop's window shows chat. The window keeps these in its own
 * storage and mirrors them to the daemon; a paired phone reads them back. The
 * phone does not write them: what it changes stays on it (`deviceText.ts`).
 */
export type DisplayPrefs = {
  font: string;
  codeFont: string;
  /** Px, or an old step name (`small`, `large`, …) until the laptop rewrites it. */
  fontSize: string;
  /** em. Empty is 0. */
  letterSpacing?: string;
  /** A multiplier. Empty is the chat's own 1.5. */
  lineHeight?: string;
  /** 400–600. Empty is 400, Regular. */
  fontWeight?: string;
  /** The name the user goes by (Settings › Display), when set. */
  userName?: string | null;
};

/** What the window shows now, from its own storage. */
export function currentDisplayPrefs(): DisplayPrefs {
  return {
    font: loadFont(),
    codeFont: loadCodeFont(),
    fontSize: storedFontSize(),
    letterSpacing: storedTracking(),
    lineHeight: storedLeading(),
    fontWeight: storedWeight(),
  };
}

/** The laptop's window tells the daemon. A phone's own settings stay on the phone. */
export function mirrorDisplayPrefs(send = api.setDisplayPrefs) {
  if (isWeb()) return;
  void send(currentDisplayPrefs()).catch(() => {});
}

export function applyDisplayPrefs(prefs: DisplayPrefs) {
  applyFont(prefs.font);
  applyCodeFont(prefs.codeFont);
  applyText(shownText(getDeviceText(), prefs));
}

let laptop: DisplayPrefs | null = null;
const listeners = new Set<() => void>();

export function getLaptopPrefs(): DisplayPrefs | null {
  return laptop;
}

function subscribe(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

/** The laptop's settings on a phone; null on the laptop or until read. */
export function useLaptopPrefs(): DisplayPrefs | null {
  return useSyncExternalStore(subscribe, getLaptopPrefs, getLaptopPrefs);
}

let own: DeviceText | null = null;

/** The phone's own text settings; the same object until one changes. */
export function getDeviceText(): DeviceText {
  return (own ??= readDeviceText());
}

export function useDeviceText(): DeviceText {
  return useSyncExternalStore(subscribe, getDeviceText, getDeviceText);
}

/** Show chat by this device's settings and the last read of the laptop's. */
export function applyDeviceText() {
  applyText(shownText(getDeviceText(), laptop));
}

/** Change one setting on this device. Null goes back to following the laptop. */
export function setDeviceText(field: TextField, value: number | null) {
  writeDeviceText(field, value);
  own = readDeviceText();
  applyDeviceText();
  for (const fn of listeners) fn();
}

/** Read the laptop's settings and show chat by them. */
export async function loadLaptopPrefs(read = api.getDisplayPrefs): Promise<void> {
  try {
    const next = await read();
    laptop = next;
    // Read again: another tab of this browser may have changed them.
    own = readDeviceText();
    // Text size is kept once. Empty means the PC has not told its size yet.
    if (own.fontSize == null && next.fontSize?.trim()) {
      writeDeviceText("fontSize", fontPxOf(next.fontSize));
      own = readDeviceText();
    }
    applyDisplayPrefs(next);
    for (const fn of listeners) fn();
  } catch {
    /* Not paired yet, or the laptop is away: read again when it is back. */
  }
}

/** On a phone: read once paired, and again whenever the page comes back. */
export function followLaptopPrefs(doc: Document = document) {
  if (!isWeb()) return;
  const readIfPaired = () => {
    if (getPairState() === "paired") void loadLaptopPrefs();
  };
  subscribePair(readIfPaired);
  doc.addEventListener("visibilitychange", () => {
    if (doc.visibilityState === "visible") readIfPaired();
  });
  readIfPaired();
}
