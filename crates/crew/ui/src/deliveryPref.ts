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
 * A normal send waits, unless the setting says to cut in.
 * The steer shortcut cuts in either way. Neither applies once the bot is idle.
 * A bot that already answered and only watches background work, such as CI,
 * is not cut into by the setting: that would stop the watch. Neither is a
 * reply already coming out: cutting in would leave it half written.
 */
export function sendSteers(
  shortcut: boolean,
  mode: Delivery,
  canSteer: boolean,
  watching = false,
  replying = false,
): boolean {
  return canSteer && (shortcut || (mode === "interrupt" && !watching && !replying));
}

/**
 * Whether `agent`'s reply to the line it is on is already in the chat. Tool
 * rows and notices land under it while it goes on growing, so they are passed
 * over; the line that started the turn ends the walk.
 */
export function replyStarted(messages: readonly ChatMessage[], agent: string): boolean {
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i];
    if (m.queued || m.optimistic) continue;
    if (m.role === "assistant" && m.from === agent) return true;
    if (m.role === "user" || m.kind === "received" || m.kind === "routine") return false;
  }
  return false;
}
