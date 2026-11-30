/**
 * How long the ping may keep failing before the window says the daemon is
 * down. One ping that misses its 900ms (a daemon busy for a moment, a phone
 * on a flaky network) is not an outage, and the banner used to flash for it.
 */
export const CONN_GRACE_MS = 3000;

/** Failed pings in a row, timed from when the first of them was sent. */
export function missStreak(grace = CONN_GRACE_MS) {
  let since: number | null = null;
  return {
    ok() {
      since = null;
    },
    /** A ping sent at `sent` failed at `now`: has the daemon been down long enough to say so? */
    miss(sent: number, now: number): boolean {
      since ??= sent;
      return now - since >= grace;
    },
  };
}
