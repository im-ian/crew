import { useLayoutEffect, useRef, useState } from "react";
import { useT } from "../LocaleContext";
import { usePopover } from "../usePopover";
import { Bot, LoaderCircle } from "../icons";
import { showsSubBadge, spanLabel, subCounts } from "../subView";
import type { AgentInfo } from "../types";
import { SubList, useNowTick } from "./SubList";

/**
 * The header's badge for what the bot's CLI runs on its own: its subagents
 * and the tasks it left in the background. It is there while any runs, turns
 * while it does, and opens the list. What ended stays on the list until then;
 * the thread's line keeps the record after.
 */
export function SubBadge({ agent }: { agent: AgentInfo }) {
  const t = useT();
  const show = showsSubBadge(agent);
  const { open, setOpen, rootRef } = usePopover(show);
  const now = useNowTick(show);
  const buttonRef = useRef<HTMLButtonElement>(null);
  // Fixed under the badge: the header clips what sticks out of it on a phone.
  const [at, setAt] = useState<{ top: number; left: number } | null>(null);
  useLayoutEffect(() => {
    if (!open) return;
    const place = () => {
      const rect = buttonRef.current?.getBoundingClientRect();
      if (!rect) return;
      const width = Math.min(440, window.innerWidth - 24);
      const left = Math.max(12, Math.min(rect.left, window.innerWidth - width - 12));
      setAt({ top: Math.round(rect.bottom + 6), left: Math.round(left) });
    };
    place();
    window.addEventListener("resize", place);
    return () => window.removeEventListener("resize", place);
  }, [open]);
  if (!show) return null;
  const { subs, running, background } = subCounts(agent);
  const label = t("sub.badge", { subs, background });
  const subList = agent.subagents ?? [];
  const tasks = agent.watch ?? [];
  return (
    <div className="head-sub-wrap" ref={rootRef}>
      <button
        ref={buttonRef}
        type="button"
        className={"head-sub" + (running || background ? " is-running" : "")}
        aria-label={label}
        aria-expanded={open}
        title={label}
        onClick={() => setOpen(!open)}
      >
        <LoaderCircle className="head-sub-ring spin" size={13} strokeWidth={2.4} aria-hidden />
        {subs ? (
          <>
            <Bot size={14} strokeWidth={2} aria-hidden />
            <span className="head-sub-count">{subs}</span>
          </>
        ) : null}
        {background ? (
          <span className="head-sub-bg">
            {subs ? t("sub.background", { n: background }) : t("sub.badgeBackground", { n: background })}
          </span>
        ) : null}
      </button>
      {open ? (
        <div
          className="sub-pop"
          role="dialog"
          aria-label={t("sub.title")}
          style={at ? { top: at.top, left: at.left } : { visibility: "hidden" }}
        >
          {subList.length ? (
            <section className="sub-group">
              <h3 className="sub-heading">{t("sub.groupSubs", { n: subList.length })}</h3>
              <SubList subs={subList} now={now} />
            </section>
          ) : null}
          {tasks.length ? (
            <section className="sub-group">
              <h3 className="sub-heading">{t("sub.groupBackground", { n: tasks.length })}</h3>
              <ul className="sub-list">
                {tasks.map((task, i) => (
                  <li key={i} className="sub-item">
                    <div className="sub-row is-task">
                      <span className="sub-mark is-running">
                        <LoaderCircle className="spin" size={14} strokeWidth={2.4} aria-hidden />
                      </span>
                      <span className="sub-what is-first">{task.what}</span>
                      <span className="sub-time">
                        {t("sub.backgroundSince", { span: spanLabel(now - task.since, t) })}
                      </span>
                    </div>
                  </li>
                ))}
              </ul>
            </section>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
