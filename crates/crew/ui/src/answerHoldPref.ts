import { useEffect, useState } from "react";
import { api } from "./api";

/** The daemon's wait before an answer to a question card goes on. */
export type AnswerHold = { enabled: boolean; secs: number };

export const ANSWER_HOLD_SECS = [3, 5, 10];

// The last value read, so settings opens on it and not on the default.
let last: AnswerHold = { enabled: true, secs: 10 };

/**
 * Read while `open`, so a change from the other device shows. A change shows at
 * once and is taken back if the daemon did not take it.
 */
export function useAnswerHold(open: boolean): [AnswerHold, (next: AnswerHold) => void] {
  const [hold, setHold] = useState(last);
  const show = (next: AnswerHold) => {
    last = next;
    setHold(next);
  };
  useEffect(() => {
    if (!open) return;
    let stale = false;
    void api.getAnswerHold().then(
      (got) => {
        if (got && !stale) show(got);
      },
      () => {},
    );
    return () => {
      stale = true;
    };
  }, [open]);
  const change = (next: AnswerHold) => {
    const before = hold;
    show(next);
    void api.setAnswerHold(next.enabled, next.secs).catch(() => show(before));
  };
  return [hold, change];
}
