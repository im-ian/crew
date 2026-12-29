import type { RegionBox, RegionNote } from "./pictureRegions";
import { pictureQuote, samePicturePath } from "./reply";

/** One picture's notes, in the order the message quoted it. */
export type RegionGroup = {
  key: string;
  ref: string;
  src: "path" | "url" | "name";
  boxes: RegionBox[];
  /** The copy with the boxes drawn on. Opening the note shows `ref` instead. */
  marked?: string;
};

/** What a sent message shows for its region notes, apart from the stored text. */
export type SentRegions = {
  /** Picture quotes hidden because that picture is attached in the same message. */
  hidden: number[];
  /** Marks with no words: a count on that attached picture, and no list. */
  badges: { key: string; count: number }[];
  /** Pictures that have at least one note. Empty marks in them still get a row. */
  groups: RegionGroup[];
};

const IMAGE_DEST = /^!\[[^\]]*\]\((<[^>\n]+>|[^)\s]+)(?:\s+"[^"]*")?\)\s*$/;

/** The path an image markdown line points at, or null when the line is not one. */
export function imageDest(line: string): string | null {
  const m = IMAGE_DEST.exec(line.trim());
  if (!m) return null;
  const raw = m[1];
  return raw.startsWith("<") && raw.endsWith(">") ? raw.slice(1, -1) : raw;
}

/**
 * One path for comparing a quote with an attachment. Spaces, parentheses,
 * Korean and `%20` are the same either way they were written. One pass, so
 * `%2520` stays the characters `%20`.
 */
export function pictureKey(ref: string): string {
  let s = ref.trim();
  if (s.startsWith("<") && s.endsWith(">") && s.length > 2) s = s.slice(1, -1).trim();
  if (/^file:/i.test(s)) {
    const rest = s.slice("file://".length).replace(/^localhost/i, "");
    try {
      s = decodeURIComponent(rest);
    } catch {
      s = rest;
    }
    return s;
  }
  return s.replace(/(?:%[0-9A-Fa-f]{2})+/g, (run) => {
    try {
      return decodeURIComponent(run);
    } catch {
      return run;
    }
  });
}

/**
 * Region notes to draw on a sent message. A picture quote is hidden only when
 * the same path is attached as an image. Words stay in the list; a picture
 * whose boxes are all empty keeps a count instead. The stored message is not
 * changed here.
 */
export function sentRegions(
  replies: { from: string; snippet: string; regions?: RegionNote }[],
  media: string,
): SentRegions {
  const dests: string[] = [];
  for (const line of media.split("\n")) {
    const dest = imageDest(line);
    if (dest) dests.push(dest);
  }
  const hidden: number[] = [];
  const badges: { key: string; count: number }[] = [];
  const groups: RegionGroup[] = [];
  const seen = new Set<string>();
  replies.forEach((reply, index) => {
    const picture = pictureQuote(reply);
    if (!picture?.regions) return;
    const key = pictureKey(picture.ref);
    // Same file as an attachment: `samePicturePath` (Windows, `~`, `%20`), and
    // the key for a `<>` or `file://` spelling that key already folds together.
    const dest = dests.find((have) => samePicturePath(have, picture.ref) || pictureKey(have) === key);
    if (dest) hidden.push(index);
    // The badge is looked up from the path the image renders, which is the attachment.
    const groupKey = dest ? pictureKey(dest) : key;
    if (!groupKey || seen.has(groupKey)) return;
    seen.add(groupKey);
    const boxes = picture.regions.boxes;
    if (boxes.some((box) => box.text.trim())) {
      groups.push({
        key: groupKey,
        ref: picture.ref,
        src: picture.src,
        boxes,
        marked: picture.regions.marked,
      });
    }
    else if (dest && boxes.length) badges.push({ key: groupKey, count: boxes.length });
  });
  return { hidden, badges, groups };
}

/** The notes as plain lines, for copying the balloon. */
export function regionCopy(groups: { boxes: RegionBox[] }[], empty: string): string {
  return groups
    .map((group) => group.boxes.map((box) => `${box.n}. ${box.text.trim() || empty}`).join("\n"))
    .filter(Boolean)
    .join("\n\n");
}
