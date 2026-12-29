import { messageClockParts } from "./clock";
import type { TFn } from "./i18n";
import { splitRegionNote, type PictureRegion } from "./pictureRegions";
import { samePicturePath } from "./reply";

/** One picture quote the daemon found in this chat. `note` runs through `marked:`. */
export type PictureQuote = {
  /** The chat row this quote was sent in. Two sends can reuse a number. */
  id: string;
  path: string;
  ts: number;
  note: string;
};

/** Which sent box a hover or a bubble row is pointing at. The number is not unique. */
export type SentMark = {
  id: string;
  /** Where this box sits among that message's boxes on this picture. */
  at: number;
};

/** A box already sent, in the picture's own pixels. */
export type SentBox = {
  id: string;
  at: number;
  n: number;
  x: number;
  y: number;
  w: number;
  h: number;
  text: string;
  ts: number;
  marked: string;
};

export function sameSentMark(a: SentMark, b: SentMark): boolean {
  return a.id === b.id && a.at === b.at;
}

/**
 * The file or web address the preview is showing. A web picture has no path,
 * so the address it was opened from is what the quote stored.
 */
export function pictureRef(shot: { path?: string; src?: string } | null | undefined): string {
  const path = shot?.path?.trim() ?? "";
  if (path) return path;
  const src = shot?.src?.trim() ?? "";
  return /^https?:\/\//i.test(src) ? src : "";
}

function parseNote(note: string) {
  return splitRegionNote(note.endsWith("\n") ? note : `${note}\n`);
}

/**
 * Sent boxes for the picture open now. A quote of another file is left out,
 * so a late answer for the picture the reader already left does not draw.
 * The marked copy is not the original: opening it does not paint the boxes again.
 */
export function sentBoxes(path: string, quotes: readonly PictureQuote[]): SentBox[] {
  if (!path) return [];
  const out: SentBox[] = [];
  const nextAt = new Map<string, number>();
  for (const quote of quotes) {
    if (!samePicturePath(path, quote.path)) continue;
    const parsed = parseNote(quote.note);
    if (!parsed.note) continue;
    let at = nextAt.get(quote.id) ?? 0;
    for (const box of parsed.note.boxes) {
      out.push({
        id: quote.id,
        at,
        n: box.n,
        x: box.x,
        y: box.y,
        w: box.w,
        h: box.h,
        text: box.text,
        ts: quote.ts,
        marked: parsed.note.marked,
      });
      at += 1;
    }
    nextAt.set(quote.id, at);
  }
  out.sort((a, b) => a.n - b.n || a.ts - b.ts);
  return out;
}

/** The next number: one past the largest already sent or drawn. */
export function nextRegionNumber(sent: readonly { n: number }[], drawn: readonly PictureRegion[]): number {
  let max = 0;
  for (const box of sent) max = Math.max(max, box.n);
  drawn.forEach((region, index) => {
    max = Math.max(max, region.n ?? index + 1);
  });
  return max + 1;
}

/**
 * Draft numbers pack after the sent ones, in the order they were drawn.
 * Removing one closes the gap. A stored `n` on a sent box is left alone.
 */
export function withDraftNumbers(sent: readonly { n: number }[], drawn: readonly PictureRegion[]): PictureRegion[] {
  let base = 0;
  for (const box of sent) base = Math.max(base, box.n);
  return drawn.map((region, index) => ({ ...region, n: base + index + 1 }));
}

/**
 * When `path` is a marked copy and the original is still there, that original.
 * Already the original, or the original is gone: null, and the copy is shown as it is.
 */
export function originalFor(
  path: string,
  quotes: readonly PictureQuote[],
  exists: (path: string) => boolean,
): string | null {
  if (!path || quotes.some((quote) => samePicturePath(path, quote.path))) return null;
  for (const quote of quotes) {
    const parsed = parseNote(quote.note);
    if (!parsed.note || !samePicturePath(path, parsed.note.marked)) continue;
    if (exists(quote.path)) return quote.path;
  }
  return null;
}

/** "오늘 오후 4:12에 보냈어요." Today is the clock. An older send keeps the date. */
export function sentWhen(ts: number, locale: string, t: TFn, now = Date.now()): string {
  const { day, time } = messageClockParts(ts, locale === "en" ? "en" : "ko", now);
  if (!time) return "";
  if (!day) return t("image.regionSentToday", { time });
  return t("image.regionSentOn", { day, time });
}
