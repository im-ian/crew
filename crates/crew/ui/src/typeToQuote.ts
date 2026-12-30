const KEY = "crew.typeToQuote";

/**
 * Typing over a chat selection quotes it. Off until this window turns it on,
 * same as the other window settings kept beside "Messages sent while working".
 */
export function loadTypeToQuote(): boolean {
  try {
    return localStorage.getItem(KEY) === "on";
  } catch {
    return false;
  }
}

export function saveTypeToQuote(on: boolean) {
  try {
    localStorage.setItem(KEY, on ? "on" : "off");
  } catch {
    /* private mode */
  }
}

export type TypeToQuoteKey = {
  key: string;
  keyCode?: number;
  metaKey?: boolean;
  ctrlKey?: boolean;
  altKey?: boolean;
  isComposing?: boolean;
};

/**
 * A key that types a character, including the first jamo of a composition
 * (`Process`, keyCode 229). Shortcuts and editing keys stay as they are.
 * Shift+letter is a character. The key is not inserted here.
 */
export function isTypeToQuoteKey(e: TypeToQuoteKey): boolean {
  if (e.metaKey || e.ctrlKey || e.altKey) return false;
  if (e.key === "Process" || e.keyCode === 229) return true;
  if (e.key.length !== 1 || e.key === " ") return false;
  return true;
}

/** Dialogs, menus, and the picture preview. Open ones only. A file pane is not one of these. */
export const TYPE_TO_QUOTE_BLOCK =
  ".modal.open, .overlay.open, [aria-modal='true'], [role='dialog'], .ctx.open, [role='menu'], .mention-menu, .plus-menu, [data-popover-open], .img-preview";

export function typeToQuoteBlocked(root: { querySelector(selector: string): unknown } = document): boolean {
  return root.querySelector(TYPE_TO_QUOTE_BLOCK) != null;
}
