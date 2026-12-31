import type { TFn } from "./i18n";
import { displayWho, sentTarget } from "./peek";
import { PICTURE_FROM, splitReplies, type Forward, type ReplyTarget } from "./reply";
import type { AgentInfo } from "./types";

/**
 * User lines still waiting, oldest first. ArrowUp walks them toward the older
 * ones. A send the daemon has not taken yet is drawn among them but has nothing
 * to edit until its row comes.
 */
export function waitingIds(
  messages: { id: string; role: string; queued?: boolean; optimistic?: boolean }[],
): string[] {
  return messages.filter((m) => m.queued && !m.optimistic && m.role === "user").map((m) => m.id);
}

type Line = { id: string; role: string; queued?: boolean; answer?: boolean };

/**
 * The newest card answer still waiting in the bot's line: the one an Enter in
 * the empty message box sends now, as ArrowUp starts from the newest line.
 */
export function waitingAnswer(messages: readonly Line[]): string | null {
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i];
    if (m.queued && m.role === "user" && m.answer) return m.id;
  }
  return null;
}

/**
 * What Enter does in an empty message box while lines wait: a picked card
 * answer goes now (its words are the card's, so there is nothing to edit); any
 * other picked line opens for editing; with nothing picked, the newest waiting
 * card answer goes now. Null leaves Enter as it is.
 */
export function enterOnWaiting(
  messages: readonly Line[],
  pick: string | null,
): { act: "send" | "edit"; id: string } | null {
  if (pick) {
    const picked = messages.find((m) => m.id === pick);
    return { act: picked?.answer ? "send" : "edit", id: pick };
  }
  const id = waitingAnswer(messages);
  return id ? { act: "send", id } : null;
}

/**
 * Move the selection through `ids`. Up from nothing picks the newest. Down
 * from the newest clears it. Up on the oldest stays there.
 */
export function stepQueuePick(
  ids: readonly string[],
  current: string | null,
  dir: "prev" | "next",
): string | null {
  if (ids.length === 0) return null;
  const at = current ? ids.indexOf(current) : -1;
  if (dir === "prev") {
    if (at <= 0) return at === 0 ? ids[0] : ids[ids.length - 1];
    return ids[at - 1];
  }
  if (at < 0 || at >= ids.length - 1) return null;
  return ids[at + 1];
}

/** What the composer opens when Enter edits a waiting line. */
export function waitingEdit(
  text: string,
  agents: AgentInfo[],
  t: TFn,
): { body: string; replies: ReplyTarget[]; forwards: Forward[] } {
  const { replies, forwards, body } = splitReplies(text);
  return {
    body,
    forwards,
    replies: replies.map((reply) => {
      // A reply to a picture is edited as it is: the quote stays on it.
      if (reply.from === PICTURE_FROM) {
        return { id: reply.id, from: reply.from, who: "", text: reply.snippet, regions: reply.regions };
      }
      const id = sentTarget(reply.from) ?? reply.from;
      const who =
        reply.from === "user"
          ? t("thread.you")
          : displayWho(id, agents.find((a) => a.id === id) ?? null, t);
      return { id: reply.id, from: reply.from, who, text: reply.snippet, partial: reply.partial };
    }),
  };
}
