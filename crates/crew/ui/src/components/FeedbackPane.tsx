// 피드백, the bot info sheet's fourth tab: the lessons the bot reads, then
// every 👍 👎 the user left on its replies, newest first, with the reason,
// the start of the reply, and which lesson it went to.
import { useEffect, useState, type ReactNode } from "react";
import { api, type FeedbackMark } from "../api";
import { offerUndo, rate, setBotFeedback, useBotFeedback } from "../feedbackStore";
import { useLocale } from "../LocaleContext";
import { CornerDownRight, ThumbsDown, ThumbsUp, Trash2 } from "../icons";
import { markState } from "../feedbackLessons";
import type { AgentInfo } from "../types";
import { FeedbackLessons } from "./FeedbackLessons";

type Filter = "all" | "up" | "down";

export function FeedbackPane({
  open,
  agent,
  onJump,
}: {
  open: boolean;
  agent: AgentInfo | null;
  /** Shows the reply a mark was left on, in the bot's chat. */
  onJump: (agent: string, msgId: string) => void;
}) {
  const { t, locale } = useLocale();
  const id = agent?.id ?? null;
  const fb = useBotFeedback(id);
  const [filter, setFilter] = useState<Filter>("all");

  // A mark left from the phone lands in the daemon, not in this copy.
  useEffect(() => {
    if (!open || !id) return;
    let live = true;
    Promise.resolve()
      .then(() => api.feedbackGet(id))
      .then((next) => {
        if (live && next) setBotFeedback(id, next);
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [open, id]);

  if (!id) return null;
  const marks = [...fb.marks].sort((a, b) => b.ts - a.ts);
  const ups = marks.filter((m) => m.up).length;
  const shown = marks.filter((m) => filter === "all" || (filter === "up") === m.up);
  const now = new Date();
  const when = (ts: number) => {
    const d = new Date(ts);
    return d.toDateString() === now.toDateString()
      ? d.toLocaleTimeString(locale, { hour: "numeric", minute: "2-digit" })
      : d.toLocaleDateString(locale, { month: "short", day: "numeric" });
  };
  const stateChip = (mark: FeedbackMark) => {
    const st = markState(mark, fb);
    const label =
      st.kind === "line"
        ? t("feedback.state.line", { n: st.n })
        : st.kind === "waiting"
          ? t("feedback.state.waiting", { n: st.count })
          : st.kind === "dropped"
            ? t("feedback.state.dropped")
            : t("feedback.state.pending");
    return <span className={"feedback-state is-" + st.kind}>{label}</span>;
  };
  const remove = (m: FeedbackMark) =>
    void rate(id, m.id, null).then(
      () => offerUndo(id, m),
      () => {},
    );
  const pills: { id: Filter; label: ReactNode; aria: string; n: number }[] = [
    { id: "all", label: t("feedback.pane.all"), aria: t("feedback.pane.all"), n: marks.length },
    { id: "up", label: <ThumbsUp size={12} />, aria: t("feedback.up"), n: ups },
    { id: "down", label: <ThumbsDown size={12} />, aria: t("feedback.down"), n: marks.length - ups },
  ];

  return (
    <div className="feedback-pane">
      <FeedbackLessons agent={id} fb={fb} open={open} />
      <div className="pane-label feedback-marks-label">{t("feedback.pane.marks")}</div>
      <p className="apply-note feedback-note">{t("feedback.pane.note")}</p>
      <div className="pill-tabs feedback-tabs" role="tablist">
        {pills.map((p) => (
          <button
            key={p.id}
            type="button"
            role="tab"
            aria-selected={filter === p.id}
            aria-label={`${p.aria} ${p.n}`}
            className={filter === p.id ? "on" : ""}
            onClick={() => setFilter(p.id)}
          >
            {p.label} <span>{p.n}</span>
          </button>
        ))}
      </div>
      {!shown.length ? (
        <p className="apply-note">{marks.length ? t("feedback.pane.noMatch") : t("feedback.pane.empty")}</p>
      ) : (
        <div className="feedback-list">
          {shown.map((m) => (
            <div key={m.id} className="feedback-item">
              <span className={"feedback-thumb" + (m.up ? " up" : " down")}>
                {m.up ? <ThumbsUp size={14} /> : <ThumbsDown size={14} />}
              </span>
              <div className="feedback-text">
                <div className={"feedback-why" + (m.reason ? "" : " none")}>
                  {m.reason || (m.up ? t("feedback.pane.keep") : t("feedback.pane.noReason"))}
                </div>
                {m.quote ? <div className="feedback-quote">{m.quote}</div> : null}
                {stateChip(m)}
              </div>
              <span className="archive-when">{when(m.ts)}</span>
              <div className="feedback-actions">
                <button
                  type="button"
                  className="archive-act"
                  title={t("archive.jump")}
                  aria-label={t("archive.jump")}
                  onClick={() => onJump(id, m.id)}
                >
                  <CornerDownRight size={15} />
                </button>
                <button
                  type="button"
                  className="archive-act"
                  title={t("feedback.pane.remove")}
                  aria-label={t("feedback.pane.remove")}
                  onClick={() => remove(m)}
                >
                  <Trash2 size={15} />
                </button>
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
