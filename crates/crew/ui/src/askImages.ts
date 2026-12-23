import type { ChoiceImage, ChoiceQuestion } from "./types";

/** Pictures on a question, and photos on one answer. */
export const MAX_PHOTOS = 6;

/** Taller than this many times its width, a picture shows its top and "view whole". */
export const TALL_RATIO = 1.6;

/** Whether a picture is much taller than wide, by the size the daemon read. */
export function isTall(img: ChoiceImage): boolean {
  return !!img.w && !!img.h && img.h / img.w > TALL_RATIO;
}

/** A picture much wider than tall: alone, it goes across the top rather than beside. */
export function isWide(img: ChoiceImage): boolean {
  return !!img.w && !!img.h && img.w / img.h >= TALL_RATIO;
}

/** A picture the card can draw: the daemon kept a copy of it. */
export function hasCopy(img: ChoiceImage | null | undefined): img is ChoiceImage & { path: string } {
  return !!img && !!img.path;
}

/** Whether any option of the question has a picture: then every row gets a picture's slot. */
export function optionsHaveImages(q: ChoiceQuestion): boolean {
  return (q.options || []).some((o) => !!o.image);
}

/** "12.4 MB", "830 KB", "0 B". */
export function byteSize(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${Math.round(n / 1024)} KB`;
  const mb = n / 1024 / 1024;
  return `${mb < 10 ? mb.toFixed(1) : Math.round(mb)} MB`;
}

/** How a picture with no copy reads: gone from a card that is done, or never loaded. */
export function missingNote(img: ChoiceImage, pending: boolean, loadFailed: boolean): "failed" | "cleared" {
  // A card still waiting never had its copy cleared; a page that would not
  // load is a failure either way.
  if (!pending && loadFailed && img.path) return "cleared";
  return "failed";
}
