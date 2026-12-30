// 👍 👎 on a bot's reply: the two buttons at the end of the balloon's chip,
// the small mark that stays on the balloon once one is pressed, the "what
// was off?" question a 👎 opens (a popover beside the balloon, a sheet on a
// phone), and the toast that puts back a mark taken back by mistake.
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { FeedbackMark } from "../api";
import {
  ask,
  closeAsk,
  dismissUndo,
  offerUndo,
  rate,
  useAsking,
  useMark,
  useUndo,
} from "../feedbackStore";
import { secretInPaste } from "../longPaste";
import { useT } from "../LocaleContext";
import { undot, type MessageKey } from "../i18n";
import { ThumbsDown, ThumbsUp } from "../icons";
import { useMobile } from "../mobile";
import { BottomSheet } from "./BottomSheet";

/** The reasons a 👎 offers as chips, in this order. */
export const REASONS: MessageKey[] = [
  "feedback.reason.wrong",
  "feedback.reason.long",
  "feedback.reason.offTask",
  "feedback.reason.noAsk",
  "feedback.reason.tone",
];
/** How much the user may type beside the chips. */
export const NOTE_MAX = 80;
/** How much of the reply goes with a mark, for the record. */
const QUOTE_MAX = 160;

export function quoteOf(text: string): string {
  return text.replace(/\s+/g, " ").trim().slice(0, QUOTE_MAX);
}

/** The chips picked and the note typed, as one reason line. */
export function reasonLine(chips: string[], note: string): string {
  return [...chips, note.trim()].filter(Boolean).join(" · ");
}

/** Takes the mark back and offers it again in the toast. */
function withdraw(agent: string, mark: FeedbackMark) {
  void rate(agent, mark.id, null).then(
    () => offerUndo(agent, mark),
    () => {},
  );
}

/** 👍 and 👎 at the end of a bot balloon's chip. */
export function RateButtons({
  agent,
  id,
  text,
  onPress,
}: {
  agent: string;
  id: string;
  text: string;
  /** Which of the reply's rows was pressed, so the mark shows beside it. */
  onPress?: () => void;
}) {
  const t = useT();
  const mark = useMark(agent, id);
  const press = (up: boolean) => {
    onPress?.();
    if (mark && mark.up === up) {
      withdraw(agent, mark);
      return;
    }
    void rate(agent, id, up, "", quoteOf(text)).catch(() => {});
    ask(up ? null : { agent, id, quote: quoteOf(text) });
  };
  return (
    <>
      <span className="rate-sep" aria-hidden="true" />
      <button
        type="button"
        className={"copy-btn rate-btn" + (mark?.up === true ? " up-on" : "")}
        title={t("feedback.up")}
        aria-label={t("feedback.up")}
        aria-pressed={mark?.up === true}
        onClick={(e) => {
          e.stopPropagation();
          press(true);
        }}
      >
        <ThumbsUp size={13} />
      </button>
      <button
        type="button"
        className={"copy-btn rate-btn" + (mark?.up === false ? " down-on" : "")}
        title={t("feedback.down")}
        aria-label={t("feedback.down")}
        aria-pressed={mark?.up === false}
        onClick={(e) => {
          e.stopPropagation();
          press(false);
        }}
      >
        <ThumbsDown size={13} />
      </button>
    </>
  );
}

/**
 * What stays on the balloon once a thumb is pressed, also without hover: the
 * thumb, and for a 👎 the start of its reason. A 👎 mark opens its reason
 * again.
 */
export function RateMark({ agent, id, text }: { agent: string; id: string; text: string }) {
  const t = useT();
  const mark = useMark(agent, id);
  if (!mark) return null;
  const label = mark.up ? t("feedback.markUp") : t("feedback.markDown");
  const why = !mark.up ? mark.reason : "";
  const body = (
    <>
      {mark.up ? <ThumbsUp size={11} /> : <ThumbsDown size={11} />}
      {why ? <span className="rate-mark-why">{why}</span> : null}
    </>
  );
  if (mark.up) {
    return (
      <span className="rate-mark up" title={label} aria-label={label}>
        {body}
      </span>
    );
  }
  return (
    <button
      type="button"
      className="rate-mark down"
      title={why ? undot(`${label} · ${why}`) : label}
      aria-label={why ? undot(`${label} · ${why}`) : label}
      onClick={(e) => {
        e.stopPropagation();
        ask({ agent, id, quote: mark.quote || quoteOf(text) });
      }}
    >
      {body}
    </button>
  );
}

/** Chips and the note it holds, from a reason line saved before. */
function splitReason(reason: string, labels: string[]): { chips: string[]; note: string } {
  const bits = reason ? reason.split(" · ") : [];
  const chips = bits.filter((b) => labels.includes(b));
  const note = bits.filter((b) => !labels.includes(b)).join(" · ");
  return { chips, note };
}

function ReasonForm({
  agent,
  id,
  quote,
  onDone,
}: {
  agent: string;
  id: string;
  quote: string;
  onDone: () => void;
}) {
  const t = useT();
  const mark = useMark(agent, id);
  const labels = REASONS.map((k) => t(k));
  const start = splitReason(mark?.reason ?? "", labels);
  const [chips, setChips] = useState<string[]>(start.chips);
  const [note, setNote] = useState(start.note.slice(0, NOTE_MAX));
  // The form closes only on a reason that was kept: a refused one stays as
  // written.
  const [failed, setFailed] = useState<string | null>(null);
  const sending = useRef(false);
  const send = () => {
    if (sending.current) return;
    sending.current = true;
    setFailed(null);
    void rate(agent, id, false, reasonLine(chips, note), quote)
      .then(onDone, (err) => {
        const secret = secretInPaste(err);
        if (secret === null) onDone();
        else if (secret) setFailed(t("feedback.ask.secret", { name: secret }));
        else setFailed(t("feedback.ask.secretGone"));
      })
      .finally(() => (sending.current = false));
  };
  return (
    <div className="rate-form">
      <div className="rate-chips" role="group" aria-label={t("feedback.ask.title")}>
        {labels.map((label) => {
          const on = chips.includes(label);
          return (
            <button
              key={label}
              type="button"
              className={"rate-chip" + (on ? " on" : "")}
              aria-pressed={on}
              onClick={() =>
                setChips((c) => (on ? c.filter((x) => x !== label) : labels.filter((l) => l === label || c.includes(l))))
              }
            >
              {label}
            </button>
          );
        })}
      </div>
      <input
        className="textin rate-note"
        value={note}
        maxLength={NOTE_MAX}
        placeholder={t("feedback.ask.placeholder")}
        aria-label={t("feedback.ask.placeholder")}
        enterKeyHint="send"
        onChange={(e) => setNote(e.target.value.slice(0, NOTE_MAX))}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.nativeEvent.isComposing) {
            e.preventDefault();
            send();
          }
        }}
      />
      <div className="rate-count">
        {note.length} / {NOTE_MAX}
      </div>
      {failed ? (
        <p className="apply-note is-error" role="alert">
          {failed}
        </p>
      ) : null}
      <div className="actions rate-actions">
        <button type="button" className="ghost" onClick={onDone}>
          {t("feedback.ask.skip")}
        </button>
        <button type="button" className="primary" onClick={send}>
          {t("feedback.ask.send")}
        </button>
      </div>
    </div>
  );
}

/**
 * The question a 👎 opens on this reply: a popover under the balloon, or a
 * sheet from the bottom on a phone. The 👎 is already saved; skipping keeps
 * it without a reason.
 */
export function ReasonAsk({ agent, id }: { agent: string; id: string }) {
  const t = useT();
  const asking = useAsking();
  const mobile = useMobile();
  const box = useRef<HTMLDivElement>(null);
  const open = !!asking && asking.agent === agent && asking.id === id;
  const close = () => ask(null);
  // A save that answers late must not close the question on another reply.
  const done = () => closeAsk(agent, id);

  useEffect(() => {
    if (!open || mobile) return;
    box.current?.scrollIntoView?.({ block: "nearest" });
    function onKey(e: KeyboardEvent) {
      if (e.key !== "Escape" || e.isComposing) return;
      e.preventDefault();
      e.stopPropagation();
      ask(null);
    }
    function onDown(e: PointerEvent) {
      const el = e.target as Node | null;
      if (box.current && el && !box.current.contains(el)) ask(null);
    }
    document.addEventListener("keydown", onKey, true);
    document.addEventListener("pointerdown", onDown, true);
    return () => {
      document.removeEventListener("keydown", onKey, true);
      document.removeEventListener("pointerdown", onDown, true);
    };
  }, [open, mobile]);

  if (!open || !asking) return null;
  const form = <ReasonForm agent={agent} id={id} quote={asking.quote} onDone={done} />;
  if (mobile) {
    return (
      <BottomSheet open title={t("feedback.ask.title")} onClose={close} className="rate-sheet">
        <p className="rate-sub">{t("feedback.ask.sub")}</p>
        {form}
      </BottomSheet>
    );
  }
  return (
    <div
      ref={box}
      className="rate-pop"
      role="dialog"
      aria-label={t("feedback.ask.title")}
      onClick={(e) => e.stopPropagation()}
    >
      <h4>{t("feedback.ask.title")}</h4>
      <p className="rate-sub">{t("feedback.ask.sub")}</p>
      {form}
    </div>
  );
}

/** "Feedback taken back · Undo", for a few seconds after a mark is taken back. */
export function FeedbackToast() {
  const t = useT();
  const undo = useUndo();
  if (!undo || typeof document === "undefined") return null;
  const { agent, mark } = undo;
  return createPortal(
    <div className="rate-toast" role="status">
      <span>{t("feedback.withdrawn")}</span>
      <button
        type="button"
        onClick={() => {
          dismissUndo();
          // A reason that has since become a secret's value stays off the mark.
          void rate(agent, mark.id, mark.up, mark.reason ?? "", mark.quote ?? "")
            .catch((err) =>
              secretInPaste(err) === null ? undefined : rate(agent, mark.id, mark.up, "", mark.quote ?? ""),
            )
            .catch(() => {});
        }}
      >
        {t("feedback.undo")}
      </button>
    </div>,
    document.body,
  );
}
