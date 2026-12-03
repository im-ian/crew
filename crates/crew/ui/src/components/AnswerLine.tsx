import { useState, type ReactNode } from "react";
import { useT } from "../LocaleContext";
import { answerLineTitle } from "../choiceView";
import type { ChatMessage, ChoiceCard } from "../types";
import { Modal } from "./Modal";

/** What a line names its card by: the card's title, else its first question. */
export function answerTitle(card: ChoiceCard | null | undefined, text: string): string {
  const title = card?.title?.trim();
  if (title) return answerLineTitle(title);
  const first = card?.questions?.[0]?.question?.trim();
  return first ? answerLineTitle(first) : answerLineTitle(text);
}

/**
 * A question card's answer that went to the bot as a message of its own
 * (its `crew ask` had stopped waiting): a line in the middle of the chat, not
 * a bubble of the user's. While the bot is busy it waits, and can be sent now
 * or taken back (which opens the card again); once sent it says so, and
 * stays. Pressed, it shows the card itself as it was answered, read only:
 * its title and background, every option with the picked ones marked,
 * typed words, fields (secrets hidden), pictures that open, and the
 * follow-ups on the path taken. A card no longer in the chat shows the
 * line's own words.
 */
export function AnswerLine({
  message,
  card,
  cardView,
  onSend,
  onCancel,
}: {
  message: ChatMessage;
  /** The card it answers (`answer_row` names this line), when it is in the chat. */
  card?: ChoiceCard | null;
  /** That card drawn read only, by the thread that has its parts. */
  cardView?: ReactNode;
  onSend?: () => void;
  onCancel?: () => void;
}) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const title = answerTitle(card, message.text);
  const waiting = !!message.queued;
  return (
    // Drawn as the folded line of a handoff: a pill as long as its words,
    // in the middle, that lights up under the pointer. No caret: pressing
    // the words opens the answer.
    <div className={"sent-answer" + (waiting ? " is-waiting" : "")} data-mid={message.id}>
      <button
        type="button"
        className="sent-answer-open"
        title={t("answer.line.open")}
        onClick={() => setOpen(true)}
      >
        <span className="sent-answer-text">{t(waiting ? "answer.line.queued" : "answer.line.done", { title })}</span>
      </button>
      {waiting && onSend ? (
        <button type="button" className="sent-answer-act" onClick={onSend}>
          {t("thread.sendQueued")}
        </button>
      ) : null}
      {waiting && onCancel ? (
        <button type="button" className="sent-answer-act" onClick={onCancel}>
          {t("thread.cancelQueued")}
        </button>
      ) : null}
      {open ? (
        <Modal open title={t("answer.modal.title", { title })} onClose={() => setOpen(false)} className="answer-modal">
          <div className="answer-modal-body">
            {cardView ?? (
              // The card is not in the loaded chat: the line's own words, secrets already masked.
              <div className="answer-modal-a answer-modal-plain">{message.text}</div>
            )}
          </div>
        </Modal>
      ) : null}
    </div>
  );
}
