import { useSyncExternalStore } from "react";

/**
 * What the picture preview is showing, for the chat bar under it. While a
 * preview is open the bar asks for a note about that picture, so what is
 * typed there reads as being about it. Null when no preview is open.
 */
let current: string | null = null;
const listeners = new Set<() => void>();

export function setPreviewNote(name: string | null): void {
  const next = name?.trim() || null;
  if (next === current) return;
  current = next;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** The name of the file the open preview shows, or null. */
export function usePreviewNote(): string | null {
  return useSyncExternalStore(subscribe, () => current, () => null);
}
