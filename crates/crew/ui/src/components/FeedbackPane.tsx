// 피드백, the bot info sheet's fourth tab: the lessons the bot reads, then
// every 👍 👎 the user left on its replies, newest first, with the reason,
// the start of the reply, and which lesson it went to.
import { useEffect, useState, type ReactNode } from "react";
import { api, type FeedbackMark } from "../api";
import { offerUndo, rate, refreshBotFeedback, useBotFeedback } from "../feedbackStore";
import { useLocale } from "../LocaleContext";
import { CornerDownRight, ThumbsDown, ThumbsUp, Trash2 } from "../icons";
import { markState } from "../feedbackLessons";
import { dateLabel, groupByDay, parseQuote } from "../feedbackFeed";
import { resolveLocalPath } from "../markdown";
import { fileSrc } from "../transport";
import type { AgentInfo } from "../types";
import { FeedbackLessons } from "./FeedbackLessons";
import { MediaPreview, type Shot } from "./MediaPreview";

type Filter = "all" | "up" | "down";

/** How often an open tab reads the daemon's copy again. */
export const REFRESH_MS = 3000;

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
  // A thumbnail opened big, with the other pictures of the same reply beside it.
  const [big, setBig] = useState<{ shots: Shot[]; start: number } | null>(null);

  // A mark left from the phone lands in the daemon, and the daemon writes the
  // lines in the background: neither reaches this copy on its own.
  useEffect(() => {
    if (!open || !id) return;
    let live = true;
    const read = () =>
      void Promise.resolve()
        .then(() => api.feedbackGet(id))
        .then((next) => {
          if (live && next) refreshBotFeedback(id, next);
        })
        .catch(() => {});
    read();
    const every = setInterval(read, REFRESH_MS);
    return () => {
      live = false;
      clearInterval(every);
    };
  }, [open, id]);

  if (!id) return null;
  const marks = fb.marks;
  const ups = marks.filter((m) => m.up).length;
  const shown = marks.filter((m) => filter === "all" || (filter === "up") === m.up);
  const now = new Date();
  const when = (ts: number) => new Date(ts).toLocaleTimeString(locale, { hour: "numeric", minute: "2-digit" });
  const days = groupByDay(shown, now);
  const stateChip = (mark: FeedbackMark) => {
    const st = markState(mark, fb, !!agent?.remote);
    if (!st) return null;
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
          {days.map((day) => (
            <section key={day.key} className="feedback-day">
              <div className="feedback-day-head">
                <span>
                  {day.kind === "today"
                    ? t("feedback.day.today")
                    : day.kind === "yesterday"
                      ? t("feedback.day.yesterday")
                      : dateLabel(day.date, locale)}
                </span>
              </div>
              {day.marks.map((m) => {
                const quote = parseQuote(m.quote);
                return (
                  <div key={m.id} className="feedback-item">
                    <span className={"feedback-thumb" + (m.up ? " up" : " down")}>
                      {m.up ? <ThumbsUp size={14} /> : <ThumbsDown size={14} />}
                    </span>
                    <div className="feedback-text">
                      <div className="feedback-head">
                        <span className={"feedback-why" + (m.reason ? "" : " none")}>
                          {m.reason || (m.up ? t("feedback.up") : t("feedback.pane.noReason"))}
                        </span>
                        <span className="archive-when">{when(m.ts)}</span>
                      </div>
                      {quote.text ? <div className="feedback-quote">{quote.text}</div> : null}
                      {quote.pictures.length ? (
                        <div className="feedback-pics">
                          {(() => {
                            const pics = quote.pictures.slice(0, 3).map((pic) => {
                              // `href` is the picture the reply wrote, so `%20` is a space.
                              // A path the app already stored is not decoded.
                              const path = resolveLocalPath(pic.href);
                              return { src: path ? fileSrc(path) : pic.href, alt: pic.alt, path: path ?? undefined };
                            });
                            const shots: Shot[] = pics.map((p) => ({ src: p.src, alt: p.alt, kind: "image", path: p.path }));
                            return pics.map((p, k) => (
                              <button
                                key={k}
                                type="button"
                                className="feedback-pic-open"
                                aria-label={t("thread.choiceImageOpen")}
                                title={t("thread.choiceImageOpen")}
                                onClick={() => setBig({ shots, start: k })}
                              >
                                <img
                                  className="feedback-pic"
                                  src={p.src}
                                  alt={p.alt}
                                  loading="lazy"
                                  onError={(e) => (e.currentTarget.parentElement!.style.display = "none")}
                                />
                              </button>
                            ));
                          })()}
                        </div>
                      ) : null}
                      {stateChip(m)}
                    </div>
                    <div className="feedback-actions">
                      {m.gone ? null : (
                        <button
                          type="button"
                          className="archive-act"
                          title={t("archive.jump")}
                          aria-label={t("archive.jump")}
                          onClick={() => onJump(id, m.id)}
                        >
                          <CornerDownRight size={15} />
                        </button>
                      )}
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
                );
              })}
            </section>
          ))}
        </div>
      )}
      {big ? <MediaPreview shots={big.shots} start={big.start} onClose={() => setBig(null)} reply={false} /> : null}
    </div>
  );
}
