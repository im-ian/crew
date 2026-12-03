import { useSyncExternalStore } from "react";

/**
 * What the picture preview is showing, for the chat bar under it. While a
 * preview is open the bar asks for a note about that picture, and a note sent
 * from it goes as a reply to that picture. Null when no preview is open.
 */
export type PreviewSubject = {
  /** What the bar names: the file's name, or the picture's alt. */
  name: string;
  /** What a bot is told it was about: the file's path, a link, or else the name. */
  ref: string;
};

let current: PreviewSubject | null = null;
const listeners = new Set<() => void>();

export function setPreviewSubject(next: PreviewSubject | null): void {
  const name = next?.name.trim() ?? "";
  const ref = next?.ref.trim() ?? "";
  const value = name ? { name, ref: ref || name } : null;
  if (value?.name === current?.name && value?.ref === current?.ref) return;
  current = value;
  for (const listener of listeners) listener();
}

/** The open preview's picture, read when something is sent. */
export function previewSubject(): PreviewSubject | null {
  return current;
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** The name of the file the open preview shows, or null. */
export function usePreviewNote(): string | null {
  return useSyncExternalStore(subscribe, () => current?.name ?? null, () => null);
}
