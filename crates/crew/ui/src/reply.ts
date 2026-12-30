import { isWindowsPath } from "./fileRef";
import { fileName, isPictureHref, resolveLocalPath } from "./markdown";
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
  /**
   * One pick of several pictures: all of them, `text` being the first. Each
   * goes out as a picture quote of its own.
   */
  refs?: string[];
};

export type ReplyHead = {
  id: string;
  from: string;
  snippet: string;
  /** Boxes the user drew on a picture they replied to. Only a picture reply has them. */
  regions?: RegionNote;
  /** The snippet is the dragged words, not a plain summary of the message. */
  partial?: boolean;
  /** Picture quotes drawn as one: all of them, `snippet` being the first. */
  refs?: string[];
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

/** A line of a block's words that reads as its `end` line gets one more `\\`. */
function escapeEnd(text: string, end: string): string {
  return text
    .split("\n")
    .map((line) => {
      let i = 0;
      while (line[i] === "\\") i += 1;
      return line.slice(i) === end ? "\\" + line : line;
    })
    .join("\n");
}

function unescapeEnd(text: string, end: string): string {
  return text
    .split("\n")
    .map((line) => {
      let i = 0;
      while (line[i] === "\\") i += 1;
      return i > 0 && line.slice(i) === end ? line.slice(1) : line;
    })
    .join("\n");
}

/**
 * A message forwarded from a chat, whole. It goes in a block of its own,
 * read by the daemon the same way (`rows.rs`, `Forward`):
 *
 *     [crew forward:<row id> chat:<bot id> from:<bot id or user> at:<ms>]
 *     <every line of the message, attachment lines included>
 *     [/crew forward]
 */
export type Forward = {
  /** The original row's id, and the chat it is in. */
  id: string;
  chat: string;
  /** Who said it there: a bot id, or `user`. */
  from: string;
  ts: number;
  text: string;
};

const FORWARD = "[crew forward:";
const FORWARD_END = "[/crew forward]";

/** One forward's block in front of `rest`, or null when there is nothing to send. */
function forwardBlock(forward: Forward): ((rest: string) => string) | null {
  const id = token(forward.id);
  const chat = token(forward.chat);
  const text = forward.text.replace(/\n+$/, "");
  if (!id || !chat || !text.trim()) return null;
  const head = `${FORWARD}${id} chat:${chat} from:${token(forward.from) || "user"} at:${Math.max(0, Math.trunc(forward.ts))}]`;
  return (rest) => `${head}\n${escapeEnd(text, FORWARD_END)}\n${FORWARD_END}\n${rest}`;
}

/** How many quotes one message can carry. */
export const MAX_REPLIES = 5;

/** One quote as it goes out. A picture quote's `snippet` is its reference. */
export type ReplyQuoted = { id: string; from: string; snippet: string; partial?: boolean; regions?: string };

const BLOCK = "[crew reply:";

/** Typed words that open like a quote block, so they are not read as one more. */
function opensBlock(body: string): boolean {
  const bare = body.replace(/^\\*/, "");
  return bare.startsWith(BLOCK) || bare.startsWith(FORWARD);
}

function escapeBody(body: string): string {
  return opensBlock(body) ? "\\" + body : body;
}

function unescapeBody(body: string): string {
  return body.startsWith("\\") && opensBlock(body) ? body.slice(1) : body;
}

/** One quote's block in front of `rest`, or null when there is nothing to quote. */
function block(quote: ReplyQuoted): ((rest: string) => string) | null {
  if (quote.from === PICTURE_FROM) {
    // One line, and otherwise the path as it is: a Mac's screenshot name holds a
    // space that is not the plain one, and the file is not found without it.
    const line = quote.snippet.replace(/\s*[\r\n]+\s*/g, " ").trim();
    if (!line) return null;
    const note = quote.regions?.trim() ?? "";
    return (rest) =>
      `[crew reply:${pictureId(line)} from:${PICTURE_FROM}]\n${line}\n\n${note && rest ? `${note}\n\n${rest}` : note || rest}`;
  }
  const id = token(quote.id);
  const from = token(quote.from) || "user";
  if (quote.partial) {
    const snippet = partialSnippet(quote.snippet);
    if (!id || !snippet) return null;
    return (rest) => `[crew reply:${id} from:${from} part]\n${escapeEnd(snippet, PARTIAL_END)}\n${PARTIAL_END}\n${rest}`;
  }
  const snippet = oneLine(plainText(quote.snippet));
  if (!id || !snippet) return null;
  return (rest) => `[crew reply:${id} from:${from}]\n${snippet}\n\n${rest}`;
}

/** The message with its quotes and then its forwards in front, one block each, in the order picked. */
export function wrapReplies(body: string, quotes: ReplyQuoted[], forwards: Forward[] = []): string {
  const blocks = [...quotes.map(block), ...forwards.map(forwardBlock)].filter((b) => b !== null);
  if (!blocks.length) return body;
  return blocks.reduceRight((rest, wrap) => wrap(rest), escapeBody(body));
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
 * summary. The message may attach that picture as well; when it does not,
 * this line is how the bot finds the file.
 */
function pictureReply(ref: string, regions = ""): ReplyQuoted {
  return { id: "", from: PICTURE_FROM, snippet: ref, regions };
}

/** The quote of one or more pictures picked in the chat. */
export function pictureTarget(refs: readonly string[]): ReplyTarget {
  return {
    id: pictureId(refs[0]),
    from: PICTURE_FROM,
    who: "",
    text: refs[0],
    ...(refs.length > 1 ? { refs: [...refs] } : null),
  };
}

/** Picture quotes that follow one another are one quote on screen. One with boxes stays alone. */
export function groupPictureReplies(replies: readonly ReplyHead[]): ReplyHead[] {
  const out: ReplyHead[] = [];
  let open = false;
  for (const reply of replies) {
    const plain = reply.from === PICTURE_FROM && !reply.regions;
    const last = out[out.length - 1];
    if (plain && open) out[out.length - 1] = { ...last, refs: [...(last.refs ?? [last.snippet]), reply.snippet] };
    else out.push(reply);
    open = plain;
  }
  return out;
}

/** What a quote in the composer sends. */
function quoted(reply: ReplyTarget): ReplyQuoted[] {
  return (reply.refs ?? [reply.text]).map((snippet) => ({
    id: reply.id,
    from: reply.from,
    snippet,
    partial: reply.partial,
    regions: reply.regions?.raw,
  }));
}

/** Whether two picks quote the same thing: a whole message, the same words of it, or a picture. */
export function sameReply(a: ReplyTarget, b: ReplyTarget): boolean {
  if (a.from === PICTURE_FROM || b.from === PICTURE_FROM) {
    return a.from === b.from && (a.refs ?? [a.text]).join("\n") === (b.refs ?? [b.text]).join("\n");
  }
  return a.id === b.id && !!a.partial === !!b.partial && (!a.partial || a.text === b.text);
}

/**
 * What goes to the bot: the message with the quotes it answers. A note typed
 * under an open picture preview also replies to that picture, after the picked
 * quotes; a new line, not an edit and not a slash command. A picture already
 * picked takes the new boxes, and a message that is full takes no more.
 * `marked` are the attached pictures with boxes on them. They go last, and the
 * limit is not theirs: boxes on an attachment never keep a message from going.
 */
export function withReply(
  raw: string,
  replies: ReplyTarget[],
  looking: { ref: string } | null,
  editing: boolean,
  regions = "",
  marked: ReplyTarget[] = [],
  forwards: Forward[] = [],
): string {
  // A picture picked alone and again in a group goes out once.
  const quotes = replies
    .flatMap(quoted)
    .filter((q, i, all) => q.from !== PICTURE_FROM || all.findIndex((o) => o.from === q.from && o.snippet === q.snippet) === i);
  if (looking && !editing && !raw.startsWith("/")) {
    const picture = pictureReply(looking.ref, regions);
    const at = quotes.findIndex((q) => q.from === PICTURE_FROM && q.snippet === looking.ref);
    if (at >= 0) {
      if (regions) quotes[at] = picture;
    } else if (replies.length < MAX_REPLIES) quotes.push(picture);
  }
  return wrapReplies(raw, [...quotes, ...marked.flatMap(quoted)], forwards);
}

/**
 * Whether the open preview's picture can go out as an image attachment.
 * A file does, whatever its extension, because that is how a picture the user
 * attached is sent. A Windows drive path is a file the same way
 * `resolveLocalPath` already reads one. A web picture does only when the
 * bubble draws that address as an image. A video, a sound, or a bare name
 * does not.
 */
export function previewCanAttach(ref: string, kind: string): boolean {
  if (kind !== "image") return false;
  const s = ref.trim();
  if (!s) return false;
  if (/^https?:\/\//i.test(s)) return isPictureHref(s);
  return resolveLocalPath(s) !== null;
}

/** The same file, so a picture already in the draft is not attached again.
 * A quote and an attachment compare through here too: Windows paths and `%20`. */
export function samePicturePath(have: string, path: string): boolean {
  if (have === path) return true;
  const a = resolveLocalPath(have);
  const b = resolveLocalPath(path);
  return a !== null && a === b;
}

/**
 * The picture on screen, when this send should carry it as an attachment.
 * `attached` are paths already in the draft. The path is returned as given:
 * a name may really contain `%20`.
 */
export function previewAttach(
  looking: { name: string; ref: string; attach?: boolean } | null,
  attached: readonly string[],
): { name: string; path: string } | null {
  if (!looking?.attach) return null;
  const path = looking.ref.trim();
  if (!path || !previewCanAttach(path, "image")) return null;
  if (attached.some((have) => samePicturePath(have, path))) return null;
  return { name: looking.name.trim() || fileName(path), path };
}

/** What a picture quote points at: where it is, and its name. Null for any other reply. */
export function pictureQuote(
  reply: { from: string; snippet: string; regions?: RegionNote } | null | undefined,
): { ref: string; name: string; src: "path" | "url" | "name"; regions?: RegionNote } | null {
  if (!reply || reply.from !== PICTURE_FROM) return null;
  const ref = reply.snippet.trim();
  if (!ref) return null;
  const src = /^https?:\/\//i.test(ref) ? "url" : resolveLocalPath(ref) !== null ? "path" : "name";
  const bare = ref.split(/[?#]/)[0];
  // A drive path has no `/` to split on. The name is the part after `\`.
  const name =
    src === "name"
      ? ref
      : src === "path" && isWindowsPath(bare)
        ? fileName(bare)
        : decodeURIComponent(bare.split("/").filter(Boolean).pop() ?? ref);
  return { ref, name, src, regions: reply.regions };
}

/** The quote block `text` opens with, and what follows it. */
function readBlock(text: string): { reply: ReplyHead; body: string } | null {
  const nl = text.indexOf("\n");
  if (nl < 0) return null;
  const line = text.slice(0, nl);
  const m = line.match(/^\[crew reply:([^\s\]]+) from:([^\]]+)\]$/);
  if (!m) return null;
  let from = m[2];
  const partial = from.endsWith(" part");
  if (partial) from = from.slice(0, -" part".length);
  if (!from) return null;
  const rest = text.slice(nl + 1);
  if (partial) {
    const lines = rest.split("\n");
    const at = lines.indexOf(PARTIAL_END);
    if (at < 0) return null;
    const reply: ReplyHead = { id: m[1], from, snippet: unescapeEnd(lines.slice(0, at).join("\n"), PARTIAL_END), partial: true };
    return { reply, body: lines.slice(at + 1).join("\n") };
  }
  const split = rest.indexOf("\n\n");
  if (split < 0) return null;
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

/** The forward block `text` opens with, and what follows it. */
function readForward(text: string): { forward: Forward; body: string } | null {
  const nl = text.indexOf("\n");
  if (nl < 0) return null;
  const m = text.slice(0, nl).match(/^\[crew forward:([^\s\]]+) chat:([^\s\]]+) from:([^\s\]]+) at:(\d+)\]$/);
  if (!m) return null;
  const lines = text.slice(nl + 1).split("\n");
  const at = lines.indexOf(FORWARD_END);
  if (at < 0) return null;
  const words = unescapeEnd(lines.slice(0, at).join("\n"), FORWARD_END).replace(/\n+$/, "");
  return {
    forward: { id: m[1], chat: m[2], from: m[3], ts: Number(m[4]), text: words },
    body: lines.slice(at + 1).join("\n"),
  };
}

/** The quotes and forwards a message opens with, in order, and the words written under them. */
export function splitReplies(text: string): { replies: ReplyHead[]; forwards: Forward[]; body: string } {
  const replies: ReplyHead[] = [];
  const forwards: Forward[] = [];
  let body = text;
  for (;;) {
    const quote = readBlock(body);
    if (quote) {
      replies.push(quote.reply);
      body = quote.body;
      continue;
    }
    const next = readForward(body);
    if (!next) break;
    forwards.push(next.forward);
    body = next.body;
  }
  return { replies, forwards, body: replies.length || forwards.length ? unescapeBody(body) : body };
}

export function replyBody(text: string): string {
  return splitReplies(text).body;
}
