import { useState, type FormEvent } from "react";
import { api, errMsg } from "../api";
import { Eye, EyeOff, Info, Lock, ShieldCheck, X } from "../icons";
import { koSubject } from "../island";
import { useLocale, useT } from "../LocaleContext";
import { cardChoice, cardScopes } from "../secrets";
import type { MessageKey } from "../locales";
import type { SecretCard as SecretCardData, SecretStorage } from "../types";
import { Seg } from "./Seg";

const STORAGE_KEY: Record<SecretStorage, MessageKey> = {
  memory: "secret.storage.memory",
  saved: "secret.storage.saved",
  keychain: "secret.storage.keychain",
};
const SCOPE_KEY: Record<SecretCardData["scope"], MessageKey> = {
  bot: "secret.scope.bot",
  group: "secret.scope.group",
  all: "secret.scope.all",
};

/**
 * A bot asks for a secret: the value goes to the daemon and never comes back,
 * not to the bot, not to the chat. The card asks one thing first, whether to
 * keep it; kept, it opens to who may use it and whether the Keychain holds it.
 */
export function SecretCard({
  card,
  agentId,
  messageId,
  asker,
}: {
  card: SecretCardData;
  agentId: string;
  messageId: string;
  /** The asking bot's name, as the card says who wants it. */
  asker: string;
}) {
  const t = useT();
  const { locale } = useLocale();
  const [value, setValue] = useState("");
  const [user, setUser] = useState("");
  const [show, setShow] = useState(false);
  const [keep, setKeep] = useState(card.storage !== "memory");
  const [keychain, setKeychain] = useState(card.storage === "keychain");
  const [scope, setScope] = useState(card.scope);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState("");

  const site = card.domains[0] ?? "";
  const title = card.user && site ? t("secret.card.login", { site }) : (card.about ?? card.name);
  const who = locale === "ko" ? koSubject(asker) : asker;
  const forLine = site
    ? t("secret.for.site", { who, site: card.domains.join(", ") })
    : t("secret.for", { who });

  if (card.state !== "pending") {
    const kept = card.state === "saved" ? t(STORAGE_KEY[card.storage]) : "";
    return (
      <div className={"choice-card secret-card is-answered is-" + card.state}>
        <div className="choice-q">
          <div className="choice-head">
            <span className="secret-lock"><Lock size={15} /></span>
            <div className="choice-title">{title}</div>
          </div>
          <div className="secret-done">
            <span className="secret-label">
              {card.user ? <code>{card.user}</code> : null}
              <code>{card.name}</code>
            </span>
            <span>
              {card.state === "saved" ? `${t("secret.saved")} · ${kept}` : t("secret.closed")}
            </span>
          </div>
          {card.state === "saved" && card.short ? <p className="secret-short">{t("secret.short")}</p> : null}
        </div>
      </div>
    );
  }

  const ready = value.length > 0 && (!card.user || user.trim().length > 0) && !sending;

  async function answer(closed: boolean) {
    if (sending) return;
    if (!closed && !ready) return;
    setSending(true);
    setError("");
    try {
      const pick = cardChoice(card, { keep, keychain, scope });
      await api.secretAnswer({
        agent: agentId,
        messageId,
        value: closed ? "" : value,
        userValue: closed || !card.user ? null : user.trim(),
        ...pick,
        closed,
      });
      setValue("");
    } catch (err) {
      setError(t("secret.failed", { error: errMsg(err) }));
      setSending(false);
    }
  }

  function submit(e: FormEvent) {
    e.preventDefault();
    void answer(false);
  }

  const scopes = cardScopes(card).map((s) => ({ value: s, label: t(SCOPE_KEY[s]) }));

  return (
    <form className="choice-card is-pending secret-card" onSubmit={submit} autoComplete="off">
      <div className="choice-q">
        <div className="choice-head">
          <span className="secret-lock"><Lock size={15} /></span>
          <div className="choice-title">{title}</div>
          <button
            type="button"
            className="choice-x"
            aria-label={t("secret.deny")}
            title={t("secret.deny")}
            onClick={() => void answer(true)}
          >
            <X size={14} />
          </button>
        </div>
        <div className="secret-for">{forLine}</div>
        <div className="secret-fields">
          {card.user ? (
            <label className="secret-field">
              <span className="secret-label"><code>{card.user}</code></span>
              <span className="secret-input">
                <input
                  className="textin"
                  value={user}
                  autoComplete="username"
                  spellCheck={false}
                  onChange={(e) => setUser(e.target.value)}
                />
              </span>
            </label>
          ) : null}
          <label className="secret-field">
            <span className="secret-label"><code>{card.name}</code></span>
            <span className="secret-input">
              <input
                className="textin"
                type={show ? "text" : "password"}
                value={value}
                autoComplete={card.user ? "current-password" : "off"}
                spellCheck={false}
                onChange={(e) => setValue(e.target.value)}
              />
              <button
                type="button"
                className="secret-eye"
                aria-label={show ? t("secret.hide") : t("secret.show")}
                title={show ? t("secret.hide") : t("secret.show")}
                onClick={() => setShow((s) => !s)}
              >
                {show ? <EyeOff /> : <Eye />}
              </button>
            </span>
          </label>
        </div>
        <div className={"secret-more" + (keep ? " is-on" : "")}>
          <label className="secret-keep is-main">
            <span>
              <b>{t("secret.keep")}</b>
              <em>{keep ? t("secret.keep.on") : t("secret.keep.off")}</em>
            </span>
            <input
              type="checkbox"
              role="switch"
              className="switch"
              checked={keep}
              aria-label={t("secret.keep")}
              onChange={(e) => setKeep(e.target.checked)}
            />
          </label>
          <div className="secret-fold" aria-hidden={!keep} inert={!keep}>
            <div className="secret-fold-in">
              <div className="secret-opt">
                <span>{t("secret.scope")}</span>
                <Seg value={scope} options={scopes} onChange={setScope} />
              </div>
              <label className="secret-keep">
                <span>
                  <b>{t("secret.keychain")}</b>
                  <em>{t("secret.keychain.note")}</em>
                </span>
                <input
                  type="checkbox"
                  role="switch"
                  className="switch"
                  checked={keychain}
                  aria-label={t("secret.keychain")}
                  onChange={(e) => setKeychain(e.target.checked)}
                />
              </label>
            </div>
          </div>
        </div>
        <div className="secret-safe">
          <ShieldCheck size={15} />
          <span>{t("secret.safe")}</span>
          <button type="button" className="secret-info" aria-label={t("secret.safe.help")}>
            <Info size={14} />
            <span className="secret-tip" role="tooltip">{t("secret.safe.how")}</span>
          </button>
        </div>
        {error ? <p className="secret-error" role="alert">{error}</p> : null}
      </div>
      <div className="choice-foot">
        <button type="button" className="secret-deny" disabled={sending} onClick={() => void answer(true)}>
          {t("secret.deny")}
        </button>
        <button type="submit" className="choice-submit" disabled={!ready}>
          {t("secret.send")}
        </button>
      </div>
    </form>
  );
}
