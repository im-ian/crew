import { useCallback, useEffect, useRef } from "react";
import type { ChatMessage } from "./types";

const KEY = "crew.delivery";

/** How a message leaves the composer while a bot is working. */
export type Delivery = "queue" | "interrupt";

/** Missing or unknown values interrupt. Queue is opt-in. */
export function deliveryFrom(stored: string | null): Delivery {
  return stored === "queue" ? "queue" : "interrupt";
}

export function loadDelivery(): Delivery {
  try {
    return deliveryFrom(localStorage.getItem(KEY));
  } catch {
    return "interrupt";
  }
}

export function saveDelivery(mode: Delivery) {
  try {
    localStorage.setItem(KEY, mode);
  } catch {
    /* private mode */
  }
}

/**
 * What a send asks of a busy bot. `true` is the shortcut: this line goes first.
 * `"in-order"` is the setting cutting in: the bot's turn stops, and lines sent
 * earlier that still wait go with this one, ahead of it.
 */
export type Steer = boolean | "in-order";

export function steerFor(shortcut: boolean, steers: boolean): Steer {
  return steers && !shortcut ? "in-order" : steers;
}

/**
 * A normal send waits, unless the setting says to cut in.
 * The steer shortcut cuts in either way. Neither applies once the bot is idle.
 * A bot that already answered and only watches background work, such as CI,
 * is not cut into by the setting: that would stop the watch. Neither is a
 * reply whose words are coming out: cutting in would leave it half written.
 * Nor is a bot compacting its session: cutting in would lose the compact.
 * Nor one with a subagent running: cutting in would end it and lose its report.
 */
export function sendSteers(
  shortcut: boolean,
  mode: Delivery,
  canSteer: boolean,
  watching = false,
  replying = false,
  compacting = false,
  delegating = false,
): boolean {
  if (!canSteer) return false;
  return shortcut || (mode === "interrupt" && !watching && !replying && !compacting && !delegating);
}

/** A reply counts as coming out this long after its words last changed. */
export const REPLY_FLOW_MS = 1000;

/**
 * Asks, at the moment of a send, whether `agent`'s reply is being written: the
 * words of one of its rows changed within the last `REPLY_FLOW_MS`. A row met
 * for the first time does not count, so opening a chat is not taken for an
 * answer streaming into it.
 */
export function useReplyFlow(messages: readonly ChatMessage[], agent: string): () => boolean {
  const chat = useRef({ agent, words: new Map<string, string>(), at: -Infinity });
  useEffect(() => {
    if (chat.current.agent !== agent) chat.current = { agent, words: new Map(), at: -Infinity };
    const { words } = chat.current;
    for (const m of messages) {
      if (m.role !== "assistant" || m.from !== agent) continue;
      // The daemon trims the end when it seals a reply: no words came.
      const now = (m.text ?? "").trimEnd();
      const was = words.get(m.id);
      if (was !== undefined && was !== now) chat.current.at = Date.now();
      words.set(m.id, now);
    }
  }, [messages, agent]);
  return useCallback(() => Date.now() - chat.current.at < REPLY_FLOW_MS, []);
}
