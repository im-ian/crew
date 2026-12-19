import { useEffect, useState } from "react";
import { useT } from "../LocaleContext";
import { Check, CircleX, LoaderCircle, X } from "../icons";
import { subStateWord, subTimeLabel } from "../subView";
import { MdBody } from "./MdBody";
import type { SubAgent } from "../types";

/** Re-reads the clock every second while `active`, so "2분째" keeps counting. */
export function useNowTick(active: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    setNow(Date.now());
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [active]);
  return active ? now : Date.now();
}

/** Done, working, failed or stopped, as the mark at the start of a line. */
export function SubStateMark({ state }: { state: SubAgent["state"] }) {
  const t = useT();
  const word = subStateWord(state, t);
  return (
    <span className={"sub-mark is-" + state} role="img" aria-label={word} title={word}>
      {state === "done" ? (
        <Check size={13} strokeWidth={2.6} />
      ) : state === "running" ? (
        <LoaderCircle className="spin" size={14} strokeWidth={2.4} />
      ) : state === "failed" ? (
        <CircleX size={14} strokeWidth={2.2} />
      ) : (
        <X size={13} strokeWidth={2.6} />
      )}
    </span>
  );
}

/**
 * The subagents one after another: how each stands, its type, what it was
 * asked and how long it took. A line that ended opens to the report it handed
 * back, or says it handed none.
 */
export function SubList({ subs, now }: { subs: readonly SubAgent[]; now: number }) {
  const t = useT();
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  function toggle(id: string) {
    setOpen((prev) => {
      const next = new Set(prev);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  }
  return (
    <ul className="sub-list">
      {subs.map((sub) => {
        const ended = sub.state !== "running";
        const shown = ended && open.has(sub.id);
        const label = [sub.kind, sub.what].filter(Boolean).join(" · ");
        const time = subTimeLabel(sub, now, t);
        return (
          <li key={sub.id} className={"sub-item is-" + sub.state}>
            <button
              type="button"
              className="sub-row"
              disabled={!ended}
              aria-expanded={ended ? shown : undefined}
              aria-label={label + ", " + subStateWord(sub.state, t) + ", " + time}
              title={ended ? t(shown ? "sub.hideReport" : "sub.showReport") : sub.what || sub.kind}
              onClick={() => toggle(sub.id)}
            >
              <SubStateMark state={sub.state} />
              <span className="sub-kind">{sub.kind || t("sub.title")}</span>
              {sub.what ? <span className="sub-what">{sub.what}</span> : null}
              <span className="sub-time">{time}</span>
            </button>
            {shown ? (
              <div className="sub-report">
                {sub.report ? (
                  <MdBody className="sub-report-text md" text={sub.report} agents={[]} />
                ) : (
                  <span className="sub-none">{t("sub.noReport")}</span>
                )}
              </div>
            ) : null}
          </li>
        );
      })}
    </ul>
  );
}
