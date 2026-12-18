import type { ChatMessage } from "./types";

/** The longest line worth offering: a longer one is a paragraph, not a next word. */
const MAX_LEN = 60;

/**
 * The words the input box offers as the user's next message, or null.
 * `fromBot` is the one the bot left at the end of its last reply (source A).
 * Without it, the line the user sends most often (source C): short, sent at
 * least twice. Local only; nothing leaves the window.
 */
export function pickSuggestion(fromBot: string | null | undefined, messages: ChatMessage[]): string | null {
  const bot = (fromBot ?? "").trim();
  if (bot) return bot;
  return habitual(messages);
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

/**
 * What to draw after `typed`: the rest of `text` when it starts with what is
 * typed (nothing typed counts), else null, so a line the user is writing
 * differently is not offered.
 */
export function ghostRest(text: string, typed: string): string | null {
  if (!text.startsWith(typed) || text.length === typed.length) return null;
  return text.slice(typed.length);
}
