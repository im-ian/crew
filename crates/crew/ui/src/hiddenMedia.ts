import { useEffect, useSyncExternalStore } from "react";
import { api } from "./api";
import { missingReason } from "./markdown";
import type { MessageKey } from "./i18n";

/** Why a picture or video under a hidden folder is not shown. */
export type MediaRefusal = "missing" | "hidden" | "sensitive" | "notMedia" | "tooLarge";

/** What `media_paths` says of one path: where to load it from, or why not. */
export type MediaAnswer = { path: string } | { reason: MediaRefusal };

/**
 * How a picture is loaded: as it is (no hidden folder in its path), not yet
 * known, from Crew's copy, or not at all.
 */
export type ShownMedia =
  | { state: "direct" }
  | { state: "pending" }
  | { state: "copy"; path: string }
  | { state: "refused"; reason: MediaRefusal };

const REASONS: readonly MediaRefusal[] = ["missing", "hidden", "sensitive", "notMedia", "tooLarge"];

/** One answer of `media_paths`; anything else reads as the old refusal of a hidden folder. */
export function mediaAnswer(raw: unknown): MediaAnswer {
  const o = (raw ?? {}) as { path?: unknown; reason?: unknown };
  if (typeof o.path === "string" && o.path) return { path: o.path };
  const reason = REASONS.find((r) => r === o.reason);
  return { reason: reason ?? "hidden" };
}

/**
 * Neither the window nor the phone serves a path under a folder whose name
 * starts with a dot. A picture or video there is shown from a copy the Mac
 * makes when the chat asks for it.
 */
export function needsCopy(path: string | null | undefined): path is string {
  return !!path && path.startsWith("/") && missingReason(path) === "hidden";
}

const answers = new Map<string, MediaAnswer>();
const asking = new Set<string>();
const listeners = new Set<() => void>();
let queue: { key: string; path: string }[] = [];

function keyOf(path: string, version: number): string {
  return `${path}\0${version}`;
}

function emit() {
  for (const fn of listeners) fn();
}

function subscribe(fn: () => void) {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

async function flush() {
  const batch = queue;
  queue = [];
  if (!batch.length) return;
  let got: unknown[] | null = null;
  try {
    got = await api.mediaPaths(batch.map((b) => b.path));
  } catch {
    got = null;
  }
  batch.forEach((b, i) => {
    asking.delete(b.key);
    answers.set(b.key, mediaAnswer(got?.[i]));
  });
  emit();
}

/** Ask once for `path`: an album's pictures go in one request. */
function ask(path: string, version: number) {
  const key = keyOf(path, version);
  if (answers.has(key) || asking.has(key)) return;
  asking.add(key);
  queue.push({ key, path });
  if (queue.length === 1) queueMicrotask(() => void flush());
}

/** What is known of `path` now, without asking. */
export function knownMedia(path: string | null | undefined, version = 0): ShownMedia {
  if (!needsCopy(path)) return { state: "direct" };
  const answer = answers.get(keyOf(path, version));
  if (!answer) return { state: "pending" };
  return "path" in answer ? { state: "copy", path: answer.path } : { state: "refused", reason: answer.reason };
}

/**
 * A copy that did not load was cleared from Settings. The next look asks the
 * Mac again, which makes it anew. Once per copy, so a copy that cannot load
 * does not ask forever.
 */
const retried = new Set<string>();
export function retryCopy(path: string, version = 0): boolean {
  const key = keyOf(path, version);
  const answer = answers.get(key);
  if (!answer || !("path" in answer) || retried.has(answer.path)) return false;
  retried.add(answer.path);
  answers.delete(key);
  ask(path, version);
  emit();
  return true;
}

/** Where to load `path` from; asks the Mac for a copy when it is under a hidden folder. */
export function useShownMedia(path: string | null | undefined, version = 0): ShownMedia {
  const needs = needsCopy(path);
  const key = needs ? keyOf(path, version) : "";
  useSyncExternalStore(
    subscribe,
    () => (key ? answers.get(key) : undefined),
    () => (key ? answers.get(key) : undefined),
  );
  useEffect(() => {
    if (needs) ask(path, version);
  }, [needs, path, version]);
  return knownMedia(path, version);
}

/** For tests: forget every answer. */
export function resetShownMedia() {
  answers.clear();
  asking.clear();
  retried.clear();
  queue = [];
}

/** For a preview page or a test: what the Mac would answer for `path`. */
export function primeShownMedia(path: string, answer: MediaAnswer, version = 0) {
  answers.set(keyOf(path, version), answer);
  emit();
}

/** The note shown in place of a picture that is not shown, by why. */
export function refusalKey(reason: MediaRefusal): MessageKey {
  switch (reason) {
    case "sensitive":
      return "file.sensitiveAt";
    case "notMedia":
      return "file.notMediaAt";
    case "tooLarge":
      return "file.tooLargeAt";
    case "hidden":
      return "file.hiddenAt";
    default:
      return "file.missingAt";
  }
}
