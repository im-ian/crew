import { useLocale } from "../LocaleContext";
import { holdQuestion } from "../rest";
import type { RestAsk, RestChoice } from "../restSend";
import { Modal } from "./Modal";

/**
 * Asked before a line the user typed goes to a bot that sleeps (its AI used up
 * its plan): keep it until the limit is over, send it now the way it always
 * went, or take it back. Closing the dialog is taking it back.
 */
export function RestSendDialog({
  ask,
  onAnswer,
}: {
  ask: RestAsk | null;
  onAnswer: (choice: RestChoice) => void;
}) {
  const { t } = useLocale();
  return (
    <Modal
      open={!!ask}
      title={t("rest.hold.title")}
      onClose={() => onAnswer("cancel")}
      closeButton={false}
      className="rest-send"
    >
      {ask ? <p>{holdQuestion(ask.asleep, t)}</p> : null}
      <p className="apply-note">{t("rest.hold.note")}</p>
      <div className="actions spread">
        <button type="button" className="ghost" onClick={() => onAnswer("cancel")}>
          {t("common.cancel")}
        </button>
        <span className="rest-send-go">
          <button type="button" className="ghost" onClick={() => onAnswer("now")}>
            {t("rest.hold.now")}
          </button>
          <button type="button" className="primary" onClick={() => onAnswer("later")} autoFocus>
            {t("rest.hold.later")}
          </button>
        </span>
      </div>
    </Modal>
  );
}
