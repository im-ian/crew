import { useState } from "react";
import { useT } from "../LocaleContext";
import { Bot, LoaderCircle } from "../icons";
import { runningIds, subEntries } from "../subView";
import type { AgentInfo, ChatMessage } from "../types";
import { SubList, useNowTick } from "./SubList";

/**
 * The thread's one line for the subagents a bot started. One is "하위
 * 에이전트에게 작업을 맡겼어요"; more than one is "작업을 3개로 나눠
 * 맡겼어요". It opens to the list and the reports, and stays after the work
 * ended, since the header's badge goes then.
 */
export function SubRun({
  items,
  agent,
  highlightId,
}: {
  items: readonly ChatMessage[];
  agent: AgentInfo | null;
  highlightId?: string | null;
}) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const subs = subEntries(items, runningIds(agent));
  const running = subs.some((s) => s.state === "running");
  const now = useNowTick(running && open);
  const hit = items.some((m) => m.id === highlightId);
  const shown = open || hit;
  if (!subs.length) return null;
  const one = subs.length === 1;
  const handed = one ? t("sub.handedToOne") : t("sub.handedTo", { n: subs.length });
  const handedTitle = one ? t("sub.handedToOne") : t("sub.handedToTitle", { n: subs.length });
  return (
    <div className={"sub-run" + (hit ? " flash" : "")} data-msg-id={items[0].id}>
      <button
        type="button"
        className="sub-run-head"
        aria-expanded={shown}
        aria-label={handedTitle}
        title={t("sub.openList")}
        onClick={() => setOpen((v) => !v)}
      >
        <Bot size={14} strokeWidth={2} aria-hidden />
        <span>{handed}</span>
        {running ? <LoaderCircle className="sub-run-ring spin" size={13} strokeWidth={2.4} aria-hidden /> : null}
      </button>
      {shown ? <SubList subs={subs} now={now} /> : null}
    </div>
  );
}
