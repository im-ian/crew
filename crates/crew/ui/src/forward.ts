import { oneLine, plainText, splitReplies } from "./reply";
import { plainSkills } from "./skillLine";
import type { ChatMessage } from "./types";

/** A message forwarded from a chat, whole. */
export type Forward = {
  /** The original row's id, and the chat it is in. */
  id: string;
  chat: string;
  /** Who said it there: a bot id, or `user`. */
  from: string;
  ts: number;
  text: string;
};

/** What forwarding message `m` of bot `chat` sends: its words and attachments, without its quotes. */
export function forwardsOf(m: ChatMessage, chat: string): Forward[] {
  const body = splitReplies(m.text || "").body.trim();
  if (!body) return [];
  return [{ id: m.id, chat, from: m.role === "user" ? "user" : m.from, ts: m.ts, text: body }];
}

/** The one line a chip or the picker shows of it. */
export function forwardSnippet(forward: Forward): string {
  return oneLine(plainText(plainSkills(forward.text)));
}

export const sameForward = (a: Forward, b: Forward) => a.chat === b.chat && a.id === b.id;
