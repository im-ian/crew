import { useEffect, useState } from "react";
import { listStamp } from "../clock";
import { Check, X } from "../icons";
import { useLocale, useT } from "../LocaleContext";
import type { AccountAsk, AgentInfo, ChoiceCard as ChoiceCardData } from "../types";
import { cardIsClosing, CloseCardDialog, keepCloseNote } from "./CloseCardDialog";
import { SiteIcon } from "./SiteIcon";

type Answer = (
  answers: string[][],
  values: string[][],
  others: string[],
  closed: boolean,
  attachments?: { path: string; name: string }[][],
  note?: string,
) => void | Promise<void>;

/** "4:32" from milliseconds. */
function clock(ms: number): string {
  const s = Math.max(0, Math.ceil(ms / 1000));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/** Where the command goes in a sentence, so it can be drawn as code. */
const CMD = "\u0000";

/**
 * Crew's own "which account" card (`card.account`): pick one of the site's
 * kept accounts, or a new one, and whether this bot keeps that pick. Ids and
 * the bots' names for them only: a password never reaches this card.
 *
 * Its answer is the plain card's: the first question's option for the
 * account, the second's first ("this time") or second ("keep") option.
 */
export function AccountCard({
  card,
  account,
  agents,
  asker,
  onAnswer,
  onUndo,
}: {
  card: ChoiceCardData;
  account: AccountAsk;
  agents: AgentInfo[];
  asker: string | null;
  onAnswer?: Answer;
  onUndo?: () => void | Promise<void>;
}) {
  const t = useT();
  const { locale } = useLocale();
  const pick = card.questions[0];
  const keepQ = card.questions[1];
  const bot = agents.find((a) => a.id === asker)?.name || asker || "";
  const pending = card.state === "pending";
  const n = account.accounts.length;
  const newId = account.offer_new ? pick?.options[n]?.id : undefined;

  // The account used last is picked to start with: one press sends it.
  const [chosen, setChosen] = useState<string | null>(() => {
    let best = -1;
    account.accounts.forEach((a, i) => {
      if (best < 0 || (a.used_at ?? 0) > (account.accounts[best].used_at ?? 0)) best = i;
    });
    return (best >= 0 ? pick?.options[best]?.id : newId) ?? null;
  });
  const [keep, setKeep] = useState(false);
  const [sent, setSent] = useState(false);
  const [askClose, setAskClose] = useState(() => cardIsClosing(card.id));
  const [now, setNow] = useState(() => Date.now());
  const until = account.until ?? null;
  const ticking = pending && until != null && until > now;
  useEffect(() => {
    if (!ticking) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [ticking]);

  const site = account.site;
  const isNew = chosen != null && chosen === newId;
  const canAnswer = pending && !!onAnswer && !sent;

  function sub() {
    const text = account.tool === "login"
      ? t("acct.subLogin", { bot, site })
      : account.command
        ? t("acct.subCmd", { bot, cmd: CMD })
        : t("acct.sub", { bot, site });
    const [before, after] = text.split(CMD);
    return after === undefined ? (
      text
    ) : (
      <>
        {before}
        <code>{account.command}</code>
        {after}
      </>
    );
  }

  const empty = () => ({
    values: card.questions.map((q) => (q.fields || []).map(() => "")),
    others: card.questions.map(() => ""),
  });

  async function send() {
    if (!canAnswer || !chosen || !pick) return;
    const keepId = keepQ?.options[keep && !isNew ? 1 : 0]?.id;
    const answers = card.questions.map((_, i) => (i === 0 ? [chosen] : i === 1 && !isNew && keepId ? [keepId] : []));
    const { values, others } = empty();
    setSent(true);
    try {
      await onAnswer!(answers, values, others, false, card.questions.map(() => []));
    } catch {
      setSent(false);
    }
  }

  async function close(note: string) {
    if (!onAnswer) return;
    const { values, others } = empty();
    setSent(true);
    try {
      await onAnswer(card.questions.map(() => []), values, others, true, [], note);
    } catch {
      setSent(false);
      keepCloseNote(card.id, note);
      setAskClose(true);
    }
  }

  const used = (at?: number | null) => (at ? t("vault.used", { when: listStamp(at, locale) }) : t("acct.neverUsed"));

  if (!pending) {
    const picked = pick?.selected?.[0];
    const idx = pick?.options.findIndex((o) => o.id === picked) ?? -1;
    const chosenAccount = idx >= 0 && idx < n ? account.accounts[idx] : null;
    const kept = !!chosenAccount && !!keepQ && keepQ.selected?.[0] === keepQ.options[1]?.id;
    const answered = card.state === "answered";
    const held = answered && card.delivery === "held";
    return (
      <div className={"choice-card acct is-ended" + (answered ? " is-answered" : " is-closed")} data-card-id={card.id}>
        <div className="acct-done">
          <SiteIcon site={site} />
          <span className="acct-main">
            {answered && chosenAccount ? (
              <b>
                {chosenAccount.user}
                {chosenAccount.about ? <i> · {chosenAccount.about}</i> : null}
              </b>
            ) : answered ? (
              <b>{t("acct.newPicked")}</b>
            ) : (
              <b>{t("acct.title", { site })}</b>
            )}
            <span>{answered ? site : card.closed_by_bot?.reason || t("acct.closedSub", { site })}</span>
          </span>
          {kept ? <span className="acct-pill">{t("acct.keptPill")}</span> : null}
          {held && onUndo ? (
            <button type="button" className="ghost sm" onClick={() => void onUndo()}>
              {t("acct.undo")}
            </button>
          ) : null}
          <span className={"acct-state" + (answered ? " is-ok" : "")}>
            {answered ? t("acct.picked") : t("thread.choiceClosed")}
          </span>
        </div>
      </div>
    );
  }

  const late = until != null && until <= now;
  return (
    <>
      <div className={"choice-card acct is-pending"} data-card-id={card.id}>
        <div className="acct-head">
          <SiteIcon site={site} />
          <span className="acct-title">
            <b>{t("acct.title", { site })}</b>
            <span>{sub()}</span>
          </span>
          {canAnswer ? (
            <button
              type="button"
              className="acct-x"
              aria-label={t("thread.choiceClose")}
              title={t("thread.choiceClose")}
              onClick={() => setAskClose(true)}
            >
              <X size={15} />
            </button>
          ) : null}
        </div>
        <div className="acct-body" role="radiogroup" aria-label={t("acct.title", { site })}>
          {account.accounts.map((a, i) => {
            const id = pick?.options[i]?.id;
            if (!id) return null;
            const on = chosen === id;
            return (
              <button
                key={id}
                type="button"
                role="radio"
                aria-checked={on}
                className={"acct-row" + (on ? " is-on" : "")}
                disabled={!canAnswer}
                onClick={() => setChosen(id)}
              >
                <span className="acct-radio" aria-hidden="true" />
                <span className="acct-main">
                  <b>{a.user}</b>
                  <span>{[a.about, used(a.used_at)].filter(Boolean).join(" · ")}</span>
                </span>
                <span className="acct-var">{a.pass_name}</span>
              </button>
            );
          })}
          {newId ? (
            <button
              type="button"
              role="radio"
              aria-checked={isNew}
              className={"acct-row acct-new" + (isNew ? " is-on" : "")}
              disabled={!canAnswer}
              onClick={() => setChosen(newId)}
            >
              <span className="acct-radio" aria-hidden="true" />
              <span className="acct-main">
                <b>{t("acct.new")}</b>
                <span>{t("acct.newSub")}</span>
              </span>
            </button>
          ) : null}
        </div>
        <div className="acct-foot">
          {keepQ ? (
            <label className={"acct-keep" + (isNew ? " is-off" : "")}>
              <input
                type="checkbox"
                checked={keep && !isNew}
                disabled={isNew || !canAnswer}
                onChange={(e) => setKeep(e.target.checked)}
              />
              <span className={"acct-check" + (keep && !isNew ? " is-on" : "")} aria-hidden="true">
                {keep && !isNew ? <Check size={12} /> : null}
              </span>
              <span className="acct-kt">
                <b>{t("acct.keep")}</b>
                <em>{t("acct.keepSub")}</em>
              </span>
            </label>
          ) : null}
          {until != null ? (
            <span className={"acct-wait" + (late ? " is-late" : "")} role={late ? "status" : undefined}>
              {late ? t("acct.late", { bot }) : t("acct.left", { time: clock(until - now) })}
            </span>
          ) : null}
          <button type="button" className="acct-send" disabled={!canAnswer || !chosen} onClick={() => void send()}>
            {isNew ? t("acct.sendNew") : t("acct.send")}
          </button>
        </div>
      </div>
      {askClose && canAnswer ? (
        <CloseCardDialog
          cardId={card.id}
          onCancel={() => setAskClose(false)}
          onClose={(note) => {
            setAskClose(false);
            void close(note);
          }}
        />
      ) : null}
    </>
  );
}
