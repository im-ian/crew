import { oneLine, plainText, splitReplies, type Forward } from "./reply";
import { plainSkills } from "./skillLine";
import type { ChatMessage } from "./types";

export type { Forward };

/** What forwarding message `m` of bot `chat` sends: its words and attachments, without its quotes. */
export function forwardsOf(m: ChatMessage, chat: string): Forward[] {
  const { forwards, body } = splitReplies(m.text || "");
  const text = body.trim();
  // One forwarded on keeps saying where it first came from.
  if (!text) return forwards;
  return [...forwards, { id: m.id, chat, from: m.role === "user" ? "user" : m.from, ts: m.ts, text }];
}

/** The one line a chip or the picker shows of it. */
export function forwardSnippet(forward: Forward): string {
  return oneLine(plainText(plainSkills(forward.text)));
}

export const sameForward = (a: Forward, b: Forward) => a.chat === b.chat && a.id === b.id;
