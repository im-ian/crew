// What the user thought of a bot's replies, per bot: the daemon keeps it in
// `feedback.json` (feedback.rs), this keeps a copy the thread reads without
// passing props down to every balloon. A bot's copy loads the first time one
// of its replies is drawn.
import { useEffect, useSyncExternalStore } from "react";
import { api, type BotFeedback, type FeedbackMark } from "./api";

const cache = new Map<string, BotFeedback>();
const loading = new Set<string>();
const listeners = new Set<() => void>();

function emit() {
  for (const fn of listeners) fn();
}

function subscribe(fn: () => void) {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

const EMPTY: BotFeedback = { marks: [] };

function load(agent: string) {
  if (!agent || cache.has(agent) || loading.has(agent)) return;
  loading.add(agent);
  // A test's stand-in api may not have it: then there is nothing to show.
  Promise.resolve()
    .then(() => api.feedbackGet(agent))
    .then((fb) => {
      cache.set(agent, fb ?? EMPTY);
      emit();
    })
    .catch(() => {})
    .finally(() => loading.delete(agent));
}

/** A bot's marks and lessons; empty until they load. */
export function useBotFeedback(agent: string | null | undefined): BotFeedback {
  const fb = useSyncExternalStore(subscribe, () => (agent ? cache.get(agent) : undefined) ?? EMPTY);
  useEffect(() => {
    if (agent) load(agent);
  }, [agent]);
  return fb;
}

/** The mark on one reply, if any. */
export function useMark(agent: string | null | undefined, id: string): FeedbackMark | undefined {
  const fb = useBotFeedback(agent);
  return fb.marks.find((m) => m.id === id);
}

/** Puts the daemon's copy in place, as after a change made elsewhere. */
export function setBotFeedback(agent: string, fb: BotFeedback) {
  cache.set(agent, fb);
  emit();
}

/** `setBotFeedback` for a read made on a timer: the same as before draws nothing. */
export function refreshBotFeedback(agent: string, fb: BotFeedback) {
  if (JSON.stringify(cache.get(agent)) !== JSON.stringify(fb)) setBotFeedback(agent, fb);
}

/**
 * Leaves, changes or (`up: null`) takes back the mark on one reply. The
 * thread shows it at once and the daemon's answer replaces it.
 */
export async function rate(agent: string, id: string, up: boolean | null, reason = "", quote = "") {
  const before = cache.get(agent) ?? EMPTY;
  const others = before.marks.filter((m) => m.id !== id);
  const old = before.marks.find((m) => m.id === id);
  const marks =
    up === null
      ? others
      : [...others, { ...old, id, up, reason: up ? "" : reason, quote: quote || old?.quote || "", ts: old?.ts ?? Date.now() }];
  setBotFeedback(agent, { ...before, marks });
  try {
    setBotFeedback(agent, await api.feedbackRate(agent, id, up, reason, quote));
  } catch (err) {
    setBotFeedback(agent, before);
    throw err;
  }
}

/** The reply whose down is asking for a reason, at most one at a time. */
export type Asking = { agent: string; id: string; quote: string } | null;
let asking: Asking = null;

export function ask(next: Asking) {
  asking = next;
  emit();
}

/** Closes the question, if it still is the one on this reply. */
export function closeAsk(agent: string, id: string) {
  if (asking?.agent === agent && asking.id === id) ask(null);
}

export function useAsking(): Asking {
  return useSyncExternalStore(subscribe, () => asking);
}

/** A mark just taken back, so the toast can put it back. */
export type Undo = { agent: string; mark: FeedbackMark; at: number } | null;
let undo: Undo = null;
let undoTimer: ReturnType<typeof setTimeout> | undefined;
/** How long the toast stays. */
export const UNDO_MS = 5000;

export function offerUndo(agent: string, mark: FeedbackMark) {
  undo = { agent, mark, at: Date.now() };
  clearTimeout(undoTimer);
  undoTimer = setTimeout(() => {
    undo = null;
    emit();
  }, UNDO_MS);
  emit();
}

export function dismissUndo() {
  clearTimeout(undoTimer);
  undo = null;
  emit();
}

export function useUndo(): Undo {
  return useSyncExternalStore(subscribe, () => undo);
}

/** Forget every copy, for tests. */
export function resetFeedbackStore() {
  cache.clear();
  loading.clear();
  asking = null;
  undo = null;
  clearTimeout(undoTimer);
  emit();
}

/** Runs a lesson change in the daemon and keeps what it answers. */
export async function changeLessons(agent: string, op: () => Promise<BotFeedback>) {
  setBotFeedback(agent, await op());
}
