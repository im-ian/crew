import { useSyncExternalStore } from "react";
import type { PictureRegion } from "./pictureRegions";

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
  /**
   * The picture on screen also goes out as an attachment. Off for a video, a
   * sound, a name with no path, or a viewer that is not the chat bar's picture.
   */
  attach?: boolean;
};

let current: PreviewSubject | null = null;
let generation = 0;
const listeners = new Set<() => void>();
const closers = new Set<() => void>();

/** Boxes the user drew on the open picture, and how to save a copy with them drawn. */
export type PreviewMark = {
  width: number;
  height: number;
  /** A URL the chat bar can draw as the small thumbnail. */
  src: string;
  regions: PictureRegion[];
  save: () => Promise<string>;
};

let mark: PreviewMark | null = null;
/** The chip above the chat bar. A new object only when the picture or the count changes. */
let chip: { src: string; count: number } | null = null;
/** Select is on, so the bar keeps the chip's height before the first box. */
let slot = false;

function rememberChip(next: PreviewMark | null): boolean {
  const count = next?.regions.length ?? 0;
  const src = count > 0 ? next?.src ?? "" : "";
  if (!src) {
    const same = chip === null;
    chip = null;
    return same;
  }
  if (chip?.src === src && chip.count === count) return true;
  chip = { src, count };
  return false;
}

export function setPreviewMark(next: PreviewMark | null): void {
  const had = (mark?.regions.length ?? 0) > 0;
  mark = next;
  const unchanged = rememberChip(next);
  const has = (mark?.regions.length ?? 0) > 0;
  // Typing in a box leaves the count as it was, so the chat bar does not
  // redraw on every letter. A new box, the last one going, or another picture
  // does: Send follows the count, and the chip follows the picture too.
  if (unchanged && had === has) return;
  for (const listener of listeners) listener();
}

/** The open picture's boxes, read when a note is sent. Null when there are none. */
export function previewMark(): PreviewMark | null {
  return mark;
}

export function setPreviewSubject(next: PreviewSubject | null): void {
  const name = next?.name.trim() ?? "";
  const ref = next?.ref.trim() ?? "";
  const value = name ? { name, ref: ref || name, attach: !!next?.attach } : null;
  if (value?.name === current?.name && value?.ref === current?.ref && !!value?.attach === !!current?.attach) return;
  generation += 1;
  current = value;
  for (const listener of listeners) listener();
}

/** The open preview's picture, read when something is sent. */
export function previewSubject(): PreviewSubject | null {
  return current;
}

/** The open picture, plus which opening it is, so a late send cannot close a newer one. */
export type OpenPreview = PreviewSubject & { generation: number };

export function openPreview(): OpenPreview | null {
  return current ? { name: current.name, ref: current.ref, attach: current.attach, generation } : null;
}

/**
 * A send closes the preview only after the daemon took it, and only while
 * that same picture is still open. Typing, or a send that was refused,
 * leaves it up.
 */
export function previewClosesOnSend(accepted: boolean, then: OpenPreview | null): boolean {
  if (!accepted || !then) return false;
  return current !== null && current.ref === then.ref && generation === then.generation;
}

/** Ask the open preview to close. Nothing is listening once it has already closed. */
export function closePreview(): void {
  for (const close of [...closers]) close();
}

export function onPreviewClose(close: () => void): () => void {
  closers.add(close);
  return () => closers.delete(close);
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** The name of the file the open preview shows, or null. */
export function usePreviewNote(): string | null {
  return useSyncExternalStore(subscribe, () => current?.name ?? null, () => null);
}

/** Whether the open picture has boxes. An empty whole-picture note can still go. */
export function usePreviewRegions(): boolean {
  return useSyncExternalStore(subscribe, () => (mark?.regions.length ?? 0) > 0, () => false);
}

/** The thumbnail and count above the chat bar, or null when the picture has no boxes. */
export function usePreviewChip(): { src: string; count: number } | null {
  return useSyncExternalStore(subscribe, () => chip, () => null);
}

/** Keep the chip's height while Select is on and the picture has no boxes yet. */
export function setPreviewSlot(next: boolean): void {
  if (slot === next) return;
  slot = next;
  for (const listener of listeners) listener();
}

export function usePreviewSlot(): boolean {
  return useSyncExternalStore(subscribe, () => slot, () => false);
}
