// The top of the 피드백 tab: the lines the bot reads from the user's
// feedback, how much room they take, and the hand edits (pin, change,
// remove, write one, bring back a dropped one). The rules that make and
// drop lines are the daemon's (feedback.rs).
import { useEffect, useRef, useState } from "react";
import { api, type BotFeedback, type FeedbackLesson } from "../api";
import { changeLessons } from "../feedbackStore";
import {
  activeLessons,
  droppedLessons,
  LINE_MAX,
  MAX_LINES,
  MAX_PINS,
  meter,
} from "../feedbackLessons";
import { secretInPaste } from "../longPaste";
import { useLocale } from "../LocaleContext";
import { Pencil, Pin, Plus, RotateCcw, Trash2 } from "../icons";
import { ConfirmDialog } from "./ConfirmDialog";

function LessonEdit({
  start,
  keep: keep0,
  onSave,
  onCancel,
}: {
  start: string;
  keep: boolean;
  onSave: (text: string, keep: boolean) => void;
  onCancel: () => void;
}) {
  const { t } = useLocale();
  const [text, setText] = useState(start.slice(0, LINE_MAX));
  const [keep, setKeep] = useState(keep0);
  const box = useRef<HTMLTextAreaElement>(null);
  useEffect(() => box.current?.focus(), []);
  const ok = text.trim().length > 0;
  const save = () => ok && onSave(text.trim(), keep);
  return (
    <div className="lesson-edit">
      <div className="seg lesson-kind-seg" role="radiogroup" aria-label={t("feedback.lesson.kind")}>
        {[true, false].map((k) => (
          <button
            key={String(k)}
            type="button"
            role="radio"
            aria-checked={keep === k}
            className={keep === k ? "on" : ""}
            onClick={() => setKeep(k)}
          >
            {k ? t("feedback.lesson.keep") : t("feedback.lesson.avoid")}
          </button>
        ))}
      </div>
      <textarea
        ref={box}
        className="textin lesson-text-in"
        rows={2}
        value={text}
        maxLength={LINE_MAX}
        aria-label={t("feedback.lesson.text")}
        placeholder={t("feedback.lesson.placeholder")}
        onChange={(e) => setText(e.target.value.replace(/\n/g, " ").slice(0, LINE_MAX))}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.nativeEvent.isComposing) {
            e.preventDefault();
            save();
          } else if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            onCancel();
          }
        }}
      />
      <div className="lesson-edit-foot">
        <span className="rate-count">
          {[...text].length} / {LINE_MAX}
        </span>
        <div className="actions rate-actions">
          <button type="button" className="ghost" onClick={onCancel}>
            {t("common.cancel")}
          </button>
          <button type="button" className="primary" disabled={!ok} onClick={save}>
            {t("feedback.lesson.save")}
          </button>
        </div>
      </div>
    </div>
  );
}

export function FeedbackLessons({ agent, fb, open }: { agent: string; fb: BotFeedback; open: boolean }) {
  const { t, locale } = useLocale();
  const [editing, setEditing] = useState<string | null>(null);
  const [removing, setRemoving] = useState<FeedbackLesson | null>(null);
  const [reads, setReads] = useState("");
  const lines = activeLessons(fb);
  const dropped = droppedLessons(fb);
  const m = meter(lines);
  const pins = lines.filter((l) => l.pinned).length;
  const room = MAX_LINES * LINE_MAX;

  // What the bot gets, as the daemon writes it, after every change.
  useEffect(() => {
    if (!open) return;
    let live = true;
    Promise.resolve()
      .then(() => api.feedbackReads(agent))
      .then((text) => live && setReads(text ?? ""))
      .catch(() => live && setReads(""));
    return () => {
      live = false;
    };
  }, [open, agent, fb]);

  useEffect(() => {
    if (!open) setRemoving(null);
  }, [open]);

  const [failed, setFailed] = useState<string | null>(null);
  // The daemon refuses a change past its rules (80 characters, 3 pins, 8 lines
  // all pinned or the user's own) and a line with a secret's value; say so
  // rather than leave it unchanged.
  const run = (op: () => Promise<BotFeedback>, done?: () => void) => {
    setFailed(null);
    void changeLessons(agent, op).then(done, (err) => {
      const secret = secretInPaste(err);
      if (secret === null) setFailed(t("feedback.lesson.failed"));
      else if (secret) setFailed(t("feedback.lesson.secret", { name: secret }));
      else setFailed(t("feedback.lesson.secretGone"));
    });
  };
  // The editor closes only on a save that went through: a refused one keeps
  // what was written.
  const saving = useRef(false);
  const put = (id: string | null, text: string, keep: boolean) => {
    if (saving.current) return;
    saving.current = true;
    run(
      () => api.feedbackLessonPut(agent, id, text, keep).finally(() => (saving.current = false)),
      () => setEditing((now) => (now === (id ?? "new") ? null : now)),
    );
  };
  const cancel = () => {
    setFailed(null);
    setEditing(null);
  };
  const day = (ts: number) => {
    const d = new Date(ts);
    return d.toDateString() === new Date().toDateString()
      ? t("feedback.lesson.today")
      : d.toLocaleDateString(locale, { month: "short", day: "numeric" });
  };

  const row = (l: FeedbackLesson) => {
    if (editing === l.id) {
      return (
        <div key={l.id} className="lesson-row is-editing">
          <LessonEdit
            start={l.text}
            keep={l.keep}
            onCancel={cancel}
            onSave={(text, keep) => put(l.id, text, keep)}
          />
        </div>
      );
    }
    const pinFull = !l.pinned && pins >= MAX_PINS;
    return (
      <div key={l.id} className={"lesson-row" + (l.pinned ? " is-pinned" : "")}>
        <span className={"lesson-kind " + (l.keep ? "keep" : "avoid")}>
          {l.keep ? t("feedback.lesson.keep") : t("feedback.lesson.avoid")}
        </span>
        <div className="lesson-body">
          <div className="lesson-text">{l.text}</div>
          <div className="lesson-meta">
            <span className="lesson-n">×{l.count}</span>
            <span>· {t("feedback.lesson.last", { when: day(l.last) })}</span>
            {l.pinned ? <span>· {t("feedback.lesson.pinned")}</span> : null}
            {l.own ? <span>· {t("feedback.lesson.own")}</span> : null}
          </div>
        </div>
        <div className="lesson-acts">
          <button
            type="button"
            className={"archive-act lesson-pin" + (l.pinned ? " is-on" : "")}
            aria-pressed={!!l.pinned}
            disabled={pinFull}
            title={pinFull ? t("feedback.lesson.pinFull") : l.pinned ? t("feedback.lesson.unpin") : t("feedback.lesson.pin")}
            aria-label={l.pinned ? t("feedback.lesson.unpin") : t("feedback.lesson.pin")}
            onClick={() => run(() => api.feedbackLessonPin(agent, l.id, !l.pinned))}
          >
            <Pin size={14} />
          </button>
          <button
            type="button"
            className="archive-act"
            title={t("feedback.lesson.edit")}
            aria-label={t("feedback.lesson.edit")}
            onClick={() => setEditing(l.id)}
          >
            <Pencil size={14} />
          </button>
          <button
            type="button"
            className="archive-act"
            title={t("feedback.lesson.remove")}
            aria-label={t("feedback.lesson.remove")}
            onClick={() => setRemoving(l)}
          >
            <Trash2 size={14} />
          </button>
        </div>
      </div>
    );
  };

  return (
    <section className="lessons" aria-labelledby="lessons-title">
      <div className="lessons-head">
        <div className="pane-label" id="lessons-title">
          {t("feedback.lesson.title")}
        </div>
        <button
          type="button"
          className="lessons-add"
          disabled={lines.length >= MAX_LINES || editing === "new"}
          onClick={() => setEditing("new")}
        >
          <Plus size={13} /> {t("feedback.lesson.add")}
        </button>
      </div>
      <div className="lessons-meter">
        <div className="lessons-bar" aria-hidden="true">
          <i className="pin" style={{ width: `${(m.pinnedChars / room) * 100}%` }} />
          <i style={{ width: `${((m.chars - m.pinnedChars) / room) * 100}%` }} />
        </div>
        <span>
          {t("feedback.lesson.meter", {
            lines: m.lines,
            max: MAX_LINES,
            chars: m.chars,
            room,
            tokens: m.tokens,
          })}
        </span>
      </div>
      <p className="apply-note lessons-note">{t("feedback.lesson.note")}</p>
      {failed ? (
        <p className="apply-note is-error" role="alert">
          {failed}
        </p>
      ) : null}
      {editing === "new" ? (
        <div className="lesson-row is-editing">
          <LessonEdit
            start=""
            keep={false}
            onCancel={cancel}
            onSave={(text, keep) => put(null, text, keep)}
          />
        </div>
      ) : null}
      {lines.length ? (
        <div className="lessons-list">{lines.map(row)}</div>
      ) : editing === "new" ? null : (
        <p className="apply-note">{t("feedback.lesson.empty")}</p>
      )}
      {dropped.length ? (
        <details className="lessons-dropped">
          <summary>{t("feedback.lesson.dropped", { n: dropped.length })}</summary>
          <div className="lessons-list">
            {dropped.map((l) => (
              <div key={l.id} className="lesson-row is-dropped">
                <span className={"lesson-kind " + (l.keep ? "keep" : "avoid")}>
                  {l.keep ? t("feedback.lesson.keep") : t("feedback.lesson.avoid")}
                </span>
                <div className="lesson-body">
                  <div className="lesson-text">{l.text}</div>
                  <div className="lesson-meta">
                    <span className="lesson-n">×{l.count}</span>
                    <span>· {t("feedback.lesson.last", { when: day(l.last) })}</span>
                  </div>
                </div>
                <div className="lesson-acts">
                  <button
                    type="button"
                    className="archive-act"
                    disabled={lines.length >= MAX_LINES}
                    title={t("feedback.lesson.restore")}
                    aria-label={t("feedback.lesson.restore")}
                    onClick={() => run(() => api.feedbackLessonRestore(agent, l.id))}
                  >
                    <RotateCcw size={14} />
                  </button>
                </div>
              </div>
            ))}
          </div>
        </details>
      ) : null}
      {reads ? (
        <div className="lessons-reads">
          <div className="pane-label">{t("feedback.lesson.reads")}</div>
          <pre className="lessons-reads-box">{reads}</pre>
        </div>
      ) : null}
      <ConfirmDialog
        over
        open={open && !!removing}
        kind="delete-lesson"
        item={removing?.text ?? ""}
        onCancel={() => setRemoving(null)}
        onConfirm={() => {
          const id = removing?.id;
          setRemoving(null);
          if (id) run(() => api.feedbackLessonRemove(agent, id));
        }}
      />
    </section>
  );
}
