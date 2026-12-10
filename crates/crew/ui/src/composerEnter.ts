import { isMobile, isTouch, useMobile, useTouch } from "./mobile";

/**
 * What an Enter in the composer does. `native` leaves the key to the editor,
 * which breaks the line itself: a phone's return, where the keyboard may be
 * finishing a Hangul syllable as the key comes.
 */
export type EnterAction = "send" | "send-anyway" | "steer" | "line" | "native";

/**
 * Enter sends and ⇧Enter breaks the line. ⌘⇧Enter cuts in. ⌘Enter sends like
 * Enter, but over an open question it goes without asking first: the same as
 * "send anyway" in the question dialog. Ctrl stands in for ⌘.
 *
 * On a phone (`enterBreaksLine`) return breaks the line, with or without ⇧,
 * and only the send button sends. A keyboard plugged into it keeps ⌘Enter and
 * ⌘⇧Enter.
 */
export function enterAction(
  e: {
    key: string;
    shiftKey?: boolean;
    metaKey?: boolean;
    ctrlKey?: boolean;
  },
  phone = false,
): EnterAction | null {
  if (e.key !== "Enter") return null;
  const cmd = !!(e.metaKey || e.ctrlKey);
  if (phone && !cmd) return "native";
  if (e.shiftKey) return cmd ? "steer" : "line";
  return cmd ? "send-anyway" : "send";
}

/**
 * A phone: the narrow layout on a screen worked by finger. Its return key
 * breaks the line in every box a message is written in; the send button sends.
 * A narrow desktop window and a tablet with room keep Enter to send.
 */
export function enterBreaksLine(): boolean {
  return isMobile() && isTouch();
}

export function useEnterBreaksLine(): boolean {
  const mobile = useMobile();
  const touch = useTouch();
  return mobile && touch;
}

/** The return key's label on a phone's keyboard (`enterkeyhint`). */
export function enterHint(phone: boolean): "enter" | "send" {
  return phone ? "enter" : "send";
}
