import { splitRegionNote, type RegionNote } from "./pictureRegions";

export type ReplyTarget = {
  id: string;
  from: string;
  who: string;
  text: string;
  /** Boxes drawn on a picture this replies to, kept so an edit does not drop them. */
  regions?: RegionNote;
  /**
   * A quote of the words the user dragged, not the whole message. The text
   * stays as selected (marks and line breaks included) up to `PARTIAL`.
   */
  partial?: boolean;
};

export type ReplyHead = {
  id: string;
  from: string;
  snippet: string;
  /** Boxes the user drew on a picture they replied to. Only a picture reply has them. */
  regions?: RegionNote;
  /** The snippet is the dragged words, not a plain summary of the message. */
  partial?: boolean;
};

const SNIPPET = 80;
/** How much of a dragged selection is sent. A whole message stays at `SNIPPET`. */
export const PARTIAL = 1000;
/** A line of its own after a partial quote, so a blank line inside the quote is not the end. */
const PARTIAL_END = "[/crew reply]";

export function oneLine(text: string, max = SNIPPET): string {
  const t = text.replace(/\s+/g, " ").trim();
  const chars = [...t];
  if (chars.length <= max) return t;
  return chars.slice(0, max).join("") + "…";
}

const LIST_ITEM = /^\s*(?:[-*+]|\d+[.)])\s+/;
const HEADING = /^\s{0,3}#{1,6}\s+/;
const FENCE = /^\s*(?:```|~~~)/;

function plainInline(line: string): string {
  // An escaped mark is a letter, not markup: set it aside until the end.
  return line
    .replace(/\\([\\`*_[\]#+\-.!>~])/g, (_, c: string) =>
      String.fromCharCode(0xe000 + c.charCodeAt(0)),
    )
    .replace(/^\s*>\s?/, "")
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/(\*\*|__|~~)(.+?)\1/g, "$2")
    .replace(/(^|[^\w*])[*_]([^*_\s][^*_]*?)[*_](?![\w*])/g, "$1$2")
    .replace(/`+([^`]*)`+/g, "$1")
    .replace(/[\ue000-\ue0ff]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0xe000))
    .trim();
}

/**
 * Markdown as the words a reader sees, for a quote. Headings and list items
 * become their own pieces joined with " · "; lines of one paragraph join with
 * a space. A snippet already folded to one line only loses its marks.
 */
export function plainText(md: string): string {
  const pieces: string[] = [];
  let cur = "";
  const flush = () => {
    if (cur) pieces.push(cur);
    cur = "";
  };
  for (const raw of md.split("\n")) {
    if (FENCE.test(raw)) continue;
    if (!raw.trim()) {
      flush();
      continue;
    }
    const item = LIST_ITEM.test(raw);
    const heading = HEADING.test(raw);
    const words = plainInline(raw.replace(HEADING, "").replace(LIST_ITEM, ""));
    if (!words) continue;
    if (item || heading) {
      flush();
      cur = words;
      if (heading) flush();
    } else {
      cur = cur ? cur + " " + words : words;
    }
  }
  flush();
  return pieces.join(" · ");
}

function token(s: string): string {
  return s.replace(/[\s\]]/g, "");
}

type GraphemeSegmenter = { segment(input: string): Iterable<{ segment: string }> };

function graphemes(text: string): string[] {
  const Seg = (Intl as unknown as {
    Segmenter?: new (locales?: string, options?: { granularity: "grapheme" }) => GraphemeSegmenter;
  }).Segmenter;
  if (typeof Seg !== "function") return Array.from(text);
  return [...new Seg(undefined, { granularity: "grapheme" }).segment(text)].map((part) => part.segment);
}

/** A dragged quote: the words as selected, cut on a grapheme after `PARTIAL`. */
/** The explain line goes after whatever is already in the field. */
export function joinDraft(cur: string, extra: string): string {
  if (!extra) return cur;
  if (!cur.trim()) return extra;
  return cur.endsWith("\n") ? cur + extra : cur + "\n" + extra;
}

export function partialSnippet(text: string, max = PARTIAL): string {
  if (!text.trim()) return "";
  const parts = graphemes(text);
  if (parts.length <= max) return text;
  return parts.slice(0, max).join("") + "…";
}

function escapePartial(text: string): string {
  return text
    .split("\n")
    .map((line) => {
      let i = 0;
      while (line[i] === "\\") i += 1;
      return line.slice(i) === PARTIAL_END ? "\\" + line : line;
    })
    .join("\n");
}

function unescapePartial(text: string): string {
  return text
    .split("\n")
    .map((line) => {
      let i = 0;
      while (line[i] === "\\") i += 1;
      return i > 0 && line.slice(i) === PARTIAL_END ? line.slice(1) : line;
    })
    .join("\n");
}

export function wrapReply(
  body: string,
  reply: { id: string; from: string; snippet: string; partial?: boolean },
): string {
  const { body: inner } = splitReply(body);
  const id = token(reply.id);
  const from = token(reply.from) || "user";
  if (reply.partial) {
    const snippet = partialSnippet(reply.snippet);
    if (!id || !snippet) return inner;
    return `[crew reply:${id} from:${from} part]\n${escapePartial(snippet)}\n${PARTIAL_END}\n${inner}`;
  }
  const snippet = oneLine(plainText(reply.snippet));
  if (!id || !snippet) return inner;
  return `[crew reply:${id} from:${from}]\n${snippet}\n\n${inner}`;
}

/** The `from` of a reply whose quote is a picture the user was looking at. */
export const PICTURE_FROM = "picture";

/** A short stable token for a picture, so its reply has an id like any other. */
export function pictureId(ref: string): string {
  let h = 5381;
  for (let i = 0; i < ref.length; i++) h = ((h << 5) + h + ref.charCodeAt(i)) >>> 0;
  return "pic-" + h.toString(36);
}

/**
 * A reply to the picture under a preview. The quote is the picture's own
 * reference on one line, as it is (a path, a link, or its name), not a
 * summary: the bot reads it to find the file, and the picture is not attached.
 */
export function wrapPictureReply(body: string, ref: string, regions = ""): string {
  const { body: inner } = splitReply(body);
  const line = ref.replace(/\s+/g, " ").trim();
  if (!line) return inner;
  const note = regions.trim();
  const text = note && inner ? `${note}\n\n${inner}` : note || inner;
  return `[crew reply:${pictureId(line)} from:${PICTURE_FROM}]\n${line}\n\n${text}`;
}

/**
 * What goes to the bot: the message with the quote it answers. An explicit
 * reply wins. With none, a note typed under an open picture preview is a
 * reply to that picture; a new line, not an edit and not a slash command.
 */
export function withReply(
  raw: string,
  reply: ReplyTarget | null,
  looking: { ref: string } | null,
  editing: boolean,
  regions = "",
): string {
  if (reply) {
    return reply.from === PICTURE_FROM
      ? wrapPictureReply(raw, reply.text, reply.regions?.raw ?? "")
      : wrapReply(raw, { id: reply.id, from: reply.from, snippet: reply.text, partial: reply.partial });
  }
  if (looking && !editing && !raw.startsWith("/")) return wrapPictureReply(raw, looking.ref, regions);
  return raw;
}

/** What a picture quote points at: where it is, and its name. Null for any other reply. */
export function pictureQuote(
  reply: { from: string; snippet: string; regions?: RegionNote } | null | undefined,
): { ref: string; name: string; src: "path" | "url" | "name"; regions?: RegionNote } | null {
  if (!reply || reply.from !== PICTURE_FROM) return null;
  const ref = reply.snippet.trim();
  if (!ref) return null;
  const src = /^https?:\/\//i.test(ref) ? "url" : ref.startsWith("/") || ref.startsWith("~") ? "path" : "name";
  const name = src === "name" ? ref : decodeURIComponent(ref.split(/[?#]/)[0].split("/").filter(Boolean).pop() ?? ref);
  return { ref, name, src, regions: reply.regions };
}

export function splitReply(text: string): { reply: ReplyHead | null; body: string } {
  const nl = text.indexOf("\n");
  if (nl < 0) return { reply: null, body: text };
  const line = text.slice(0, nl);
  const m = line.match(/^\[crew reply:([^\s\]]+) from:([^\]]+)\]$/);
  if (!m) return { reply: null, body: text };
  let from = m[2];
  const partial = from.endsWith(" part");
  if (partial) from = from.slice(0, -" part".length);
  if (!from) return { reply: null, body: text };
  const rest = text.slice(nl + 1);
  if (partial) {
    const lines = rest.split("\n");
    const at = lines.indexOf(PARTIAL_END);
    if (at < 0) return { reply: null, body: text };
    const reply: ReplyHead = { id: m[1], from, snippet: unescapePartial(lines.slice(0, at).join("\n")), partial: true };
    return { reply, body: lines.slice(at + 1).join("\n") };
  }
  const split = rest.indexOf("\n\n");
  if (split < 0) return { reply: null, body: text };
  const reply: ReplyHead = { id: m[1], from, snippet: rest.slice(0, split) };
  let body = rest.slice(split + 2);
  // The boxes ride in the body for the bot; people see them on the quote.
  if (reply.from === PICTURE_FROM) {
    const { note, body: after } = splitRegionNote(body);
    if (note) {
      reply.regions = note;
      body = after;
    }
  }
  return { reply, body };
}

export function replyBody(text: string): string {
  return splitReply(text).body;
}
