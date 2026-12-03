import { useState } from "react";
import { api } from "../api";
import { useT } from "../LocaleContext";
import { fileSrc } from "../transport";
import { isWeb } from "../web";
import { answerLineTitle, answerSummary } from "../choiceView";
import type { ChatMessage, ChoiceCard } from "../types";
import { AnswerImages } from "./ChoiceMedia";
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
 * stays. Pressed, it shows the answer: what was picked and typed per
 * question, pictures as thumbnails, secret fields hidden.
 */
export function AnswerLine({
  message,
  card,
  onSend,
  onCancel,
}: {
  message: ChatMessage;
  /** The card it answers (`answer_row` names this line), when it is in the chat. */
  card?: ChoiceCard | null;
  onSend?: () => void;
  onCancel?: () => void;
}) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const openFile = (path: string) => {
    if (isWeb()) window.open(fileSrc(path), "_blank", "noopener");
    else void api.openPath(path);
  };
  const title = answerTitle(card, message.text);
  const waiting = !!message.queued;
  const rows = (card?.questions ?? [])
    .map((q) => ({
      q,
      said: answerSummary(
        q,
        q.selected,
        (q.fields ?? []).map((f) => f.value ?? ""),
        q.other ?? "",
      ),
    }))
    .filter(({ q, said }) => said || (q.answer_images ?? []).length);
  return (
    <div className="answer-line-wrap" data-mid={message.id}>
      <span className={"answer-line" + (waiting ? " is-waiting" : "")}>
        <button type="button" className="answer-line-open" title={t("answer.line.open")} onClick={() => setOpen(true)}>
          {t(waiting ? "answer.line.queued" : "answer.line.done", { title })}
        </button>
        {waiting && onSend ? (
          <button type="button" className="answer-line-act" onClick={onSend}>
            {t("thread.sendQueued")}
          </button>
        ) : null}
        {waiting && onCancel ? (
          <button type="button" className="answer-line-act" onClick={onCancel}>
            {t("thread.cancelQueued")}
          </button>
        ) : null}
      </span>
      {open ? (
        <Modal open title={t("answer.modal.title", { title })} onClose={() => setOpen(false)} className="answer-modal">
          <div className="answer-modal-body">
            {rows.length ? (
              rows.map(({ q, said }, i) => (
                <div className="answer-modal-row" key={i}>
                  <div className="answer-modal-q">{q.question}</div>
                  {said ? <div className="answer-modal-a">{said}</div> : null}
                  {(q.answer_images ?? []).length ? (
                    <AnswerImages images={q.answer_images ?? []} onOpenFile={openFile} />
                  ) : null}
                </div>
              ))
            ) : (
              // The card is not in the loaded chat: the line's own words, secrets already masked.
              <div className="answer-modal-a answer-modal-plain">{message.text}</div>
            )}
          </div>
        </Modal>
      ) : null}
    </div>
  );
}
