import { useT } from "../LocaleContext";
import { answerLineTitle } from "../choiceView";
import type { ChatMessage } from "../types";

/**
 * A question card's answer that went to the bot as a message of its own
 * (its `crew ask` had stopped waiting): a line in the middle of the chat, not
 * a bubble of the user's. While the bot is busy it waits, and can be sent now
 * or taken back; once sent it says so, and stays.
 */
export function AnswerLine({
  message,
  onSend,
  onCancel,
}: {
  message: ChatMessage;
  onSend?: () => void;
  onCancel?: () => void;
}) {
  const t = useT();
  const title = answerLineTitle(message.text);
  const waiting = !!message.queued;
  return (
    <div className="answer-line-wrap" data-mid={message.id}>
      <span className={"answer-line" + (waiting ? " is-waiting" : "")} title={message.text}>
        <span>{t(waiting ? "answer.line.queued" : "answer.line.done", { title })}</span>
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
    </div>
  );
}
