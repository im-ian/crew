// A long text pasted into the chat box becomes an attachment, not words in the box.
// What counts as long, and what the attachment is called, is decided here.
import { linkMarkdown, pasteSegments } from "./inputLinks";

/** This many letters or more is a long paste. */
export const LONG_PASTE_CHARS = 1000;
/** This many lines or more is one too, however short they are. */
export const LONG_PASTE_LINES = 20;
/** The most letters of the first line the chip shows. It cuts what does not fit itself. */
const LEAD_CHARS = 80;
/** The most of them kept in the attachment's name. */
const NAME_CHARS = 20;

/** How the daemon's refusal of a text holding a secret starts (`SECRET_IN_TEXT`). */
const SECRET_IN_TEXT = "secret-in-text:";

/** Lines of `text`. A line break at the very end starts no line. */
export function lineCount(text: string): number {
  const body = text.replace(/\n+$/, "");
  return body ? body.split("\n").length : 0;
}

export function isLongPaste(text: string): boolean {
  const body = text.trim();
  return body.length >= LONG_PASTE_CHARS || lineCount(body) >= LONG_PASTE_LINES;
}

/** What was copied, as text: its line breaks as `\n`, its links as `[words](address)`. */
export function pastedText(data: DataTransfer | null): string {
  const plain = (data?.getData("text/plain") ?? "").replace(/\r\n?/g, "\n");
  const pieces = pasteSegments(plain, data?.getData("text/html") ?? "");
  if (!pieces) return plain;
  return pieces.map((p) => ("link" in p ? linkMarkdown(p.link.text, p.link.href) : p.text)).join("");
}

/** A pasted `/command`: it runs only as the words of a message. A path does not count. */
const COMMAND = /^\s*\/[\w:.-]+(?=\s|$)/;

/**
 * Whether a paste goes in as an attachment. `before` is what the box holds: words
 * given to a `/command` stay with it.
 */
export function pasteAttaches(text: string, before: string): boolean {
  if (!isLongPaste(text)) return false;
  return !COMMAND.test(before.trim() ? before : text);
}

/** The start of the first line with words, as the chip shows it. */
export function pasteLead(text: string): string {
  for (const raw of text.split("\n")) {
    // Marks that would end the link the bot reads, or that mean something in a file name.
    const line = raw.replace(/[[\]\\`*_~<>|#/:"?]+/g, " ").replace(/\s+/g, " ").trim();
    if (!line) continue;
    return Array.from(line).slice(0, LEAD_CHARS).join("").trim();
  }
  return "";
}

/** `붙여넣은 글 · first line.txt`: the name in the sent balloon, and the one the bot reads. */
export function pasteName(kind: string, text: string): string {
  const letters = Array.from(pasteLead(text));
  let lead = letters.slice(0, NAME_CHARS).join("");
  // Cut between words when that keeps most of it. No "…": the sent chip adds its own.
  if (letters.length > NAME_CHARS && letters[NAME_CHARS] !== " ") {
    const at = lead.lastIndexOf(" ");
    if (at > NAME_CHARS / 2) lead = lead.slice(0, at);
  }
  lead = lead.replace(/[\s.,(]+$/, "");
  return `${lead ? `${kind} · ${lead}` : kind}.txt`;
}

/** The secret a refused paste holds, or null when it failed for another reason. */
export function secretInPaste(err: unknown): string | null {
  const text = err instanceof Error ? err.message : String(err);
  return text.startsWith(SECRET_IN_TEXT) ? text.slice(SECRET_IN_TEXT.length) : null;
}
