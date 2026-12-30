import type { ChatMessage } from "./types";

/** The longest line worth offering: a longer one is a paragraph, not a next word. */
const MAX_LEN = 60;

export type Suggestion = {
  text: string;
  /** The reply it came with, or null for a line the user sends often. */
  reply: string | null;
};

/**
 * What the input box offers as the user's next message, or null.
 * `fromBot` is what the bot left at the end of its last reply (source A), with
 * the reply's id. Without it, the line the user sends most often (source C):
 * short, sent at least twice. Local only; nothing leaves the window.
 */
export function pickSuggestion(
  fromBot: { suggest?: string | null; suggest_id?: string | null },
  messages: ChatMessage[],
): Suggestion | null {
  const text = (fromBot.suggest ?? "").trim();
  if (text) return { text, reply: fromBot.suggest_id ?? text };
  const line = habitual(messages);
  return line ? { text: line, reply: null } : null;
}

// What Esc put away in each chat, for as long as the window is open: the reply
// whose suggestion it was, and the user's own frequent lines. A bot's next
// reply is a new suggestion, whatever its words. A frequent line comes from no
// reply, so it would be back after every one: it stays away in that chat.
const away = new Map<string, { reply: string | null; lines: Set<string> }>();

export function putAway(chat: string, one: Suggestion) {
  const kept = away.get(chat) ?? { reply: null, lines: new Set<string>() };
  if (one.reply === null) kept.lines.add(one.text);
  else kept.reply = one.reply;
  away.set(chat, kept);
}

export function isPutAway(chat: string, one: Suggestion): boolean {
  const kept = away.get(chat);
  if (!kept) return false;
  return one.reply === null ? kept.lines.has(one.text) : kept.reply === one.reply;
}

/** For tests: nothing was put away. */
export function resetPutAway() {
  away.clear();
}

/** The short line this user sends most, ties to the newer one. */
export function habitual(messages: ChatMessage[]): string | null {
  const seen = new Map<string, { n: number; at: number }>();
  messages.forEach((m, at) => {
    if (m.role !== "user" || m.answer || m.queued) return;
    const line = (m.text ?? "").trim();
    // A line with a quote head, a mention or a break is one-off by nature.
    if (!line || line.length > MAX_LEN || /[\n@]|^\[crew /.test(line)) return;
    const e = seen.get(line);
    seen.set(line, { n: (e?.n ?? 0) + 1, at });
  });
  let best: [string, { n: number; at: number }] | null = null;
  for (const entry of seen) {
    if (entry[1].n < 2) continue;
    if (!best || entry[1].n > best[1].n || (entry[1].n === best[1].n && entry[1].at > best[1].at)) best = entry;
  }
  return best ? best[0] : null;
}
