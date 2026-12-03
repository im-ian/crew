/**
 * Whether the bot list is reaching the window. The ping says the daemon
 * answers; this says whether what it answers lands. A list that keeps failing
 * used to leave the window empty with no banner: the ping alone owned the
 * connection state, and a failed list was only logged to a console nobody
 * reads (a window after an update stayed empty until Crew was force-quit).
 */

/** Failing this long while the daemon answers: say it on the banner. */
export const LIST_FAIL_SAY_MS = 6000;
/** No list at all, or only failures, this long while the daemon answers: the page is stuck. */
export const LIST_STUCK_MS = 20000;
/** A stuck page reloads at most once in this long, so a fault that survives a reload cannot loop. */
export const RELOAD_GAP_MS = 120000;

export function listHealth() {
  let answeringSince: number | null = null;
  let landed = false;
  let failingSince: number | null = null;
  let lastError = "";
  return {
    /** The ping answered. */
    answered(now: number) {
      answeringSince ??= now;
    },
    /** The ping failed: what the list does now says nothing about the page. */
    unanswered() {
      answeringSince = null;
      failingSince = null;
    },
    /** A list reached the bot list in the window. */
    landed() {
      landed = true;
      failingSince = null;
    },
    failed(now: number, error: string) {
      failingSince ??= now;
      lastError = error;
    },
    /** A new daemon: nothing it sent has landed yet. */
    restart(now: number) {
      landed = false;
      failingSince = null;
      answeringSince = now;
    },
    /** The list keeps failing while the daemon answers. */
    failing(now: number): boolean {
      return answeringSince !== null && failingSince !== null && now - failingSince >= LIST_FAIL_SAY_MS;
    },
    /** The daemon answers, and no list has landed for a long while. */
    stuck(now: number): boolean {
      if (answeringSince === null) return false;
      if (!landed) return now - answeringSince >= LIST_STUCK_MS;
      return failingSince !== null && now - failingSince >= LIST_STUCK_MS;
    },
    error(): string {
      return lastError;
    },
  };
}

/** A different pid answering than before: the daemon was replaced. */
export function daemonReplaced(before: number | null | undefined, now: number | null | undefined): boolean {
  return before != null && now != null && before !== now;
}

/** Whether a stuck page may reload now, given when it last did. */
export function mayReload(lastReload: number | null, now: number): boolean {
  return lastReload === null || now - lastReload >= RELOAD_GAP_MS;
}
