import { useRef, useState, type ClipboardEvent, type FormEvent } from "react";
import { api, errMsg } from "../api";
import { readClipboard } from "../clipboard";
import { Clipboard, Eye, EyeOff, Info, Lock, ShieldCheck, X } from "../icons";
import { koSubject } from "../koParticle";
import { useLocale, useT } from "../LocaleContext";
import type { MessageKey } from "../locales";
import { cardChoice, cardScopes, envFill, looksLikeEnv } from "../secrets";
import type { SecretCard as SecretCardData } from "../types";
import { undot } from "../i18n";
import { cardIsClosing, CloseCardDialog, keepCloseNote } from "./CloseCardDialog";
import { Seg } from "./Seg";

const SCOPE_KEY: Record<SecretCardData["scope"], MessageKey> = {
  bot: "secret.scope.bot",
  group: "secret.scope.group",
  all: "secret.scope.all",
};

/**
 * A bot asks for secrets: the values go to the daemon and never come back,
 * not to the bot, not to the chat. One row per name the bot asked for; a
 * login reads 아이디 and 비밀번호, since the names an account goes by are the
 * bot's. The card asks one thing first, whether to keep it; kept, it opens to
 * who may use it and whether the Keychain holds a copy.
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
  const fields = card.fields;
  // A login shows its site and 아이디 · 비밀번호, never the names the bot goes by.
  const login = card.login ?? (!!card.user && fields.length === 1);
  const [values, setValues] = useState<string[]>(() => fields.map(() => ""));
  const [user, setUser] = useState("");
  const [shown, setShown] = useState<boolean[]>(() => fields.map(() => false));
  const [keep, setKeep] = useState(card.storage !== "memory");
  const [keychain, setKeychain] = useState(card.keychain);
  const [scope, setScope] = useState(card.scope);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState("");
  const [pasted, setPasted] = useState("");
  const inputs = useRef<(HTMLInputElement | null)[]>([]);
  const [askClose, setAskClose] = useState(() => cardIsClosing(card.id));

  const sites = [...new Set(fields.flatMap((f) => f.domains))];
  const site = sites[0] ?? "";
  const title = login && site ? t("secret.card.login", { site }) : (fields[0]?.about ?? fields.map((f) => f.name).join(" · "));
  const who = locale === "ko" ? koSubject(asker) : asker;
  const forLine = sites.length
    ? t("secret.for.site", { who, site: sites.join(", ") })
    : t("secret.for", { who });

  if (card.state !== "pending") {
    const kept =
      card.storage === "memory"
        ? t("secret.storage.memory")
        : card.keychain
          ? t("secret.storage.keychain")
          : t("secret.storage.saved");
    return (
      <div className={"choice-card secret-card is-answered is-" + card.state}>
        <div className="choice-q">
          <div className="choice-head">
            <span className="secret-lock"><Lock size={15} /></span>
            <div className="choice-title">{title}</div>
          </div>
          <div className="secret-done">
            {/* An account is known by its site; the names it goes by are the bot's. */}
            {login ? null : (
              <span className="secret-label">
                {fields.map((f) => <code key={f.name}>{f.name}</code>)}
              </span>
            )}
            <span>{card.state === "saved" ? undot(`${t("secret.saved")} · ${kept}`) : t("secret.closed")}</span>
          </div>
          {card.state === "saved" && card.short?.length ? <p className="secret-short">{t("secret.short")}</p> : null}
        </div>
      </div>
    );
  }

  const ready = values.every((v) => v.length > 0) && (!card.user || user.trim().length > 0) && !sending;

  async function answer(closed: boolean, note = "") {
    if (sending) return;
    if (!closed && !ready) return;
    setSending(true);
    setError("");
    try {
      await api.secretAnswer({
        agent: agentId,
        messageId,
        values: closed ? fields.map(() => "") : values,
        userValue: closed || !card.user ? null : user.trim(),
        ...cardChoice(card, { keep, keychain, scope }),
        closed,
        ...(note ? { note } : {}),
      });
      setValues(fields.map(() => ""));
    } catch (err) {
      setError(t("secret.failed", { error: errMsg(err) }));
      setSending(false);
      if (closed) {
        keepCloseNote(card.id, note);
        setAskClose(true);
      }
    }
  }

  function submit(e: FormEvent) {
    e.preventDefault();
    void answer(false);
  }

  // KEY=VALUE lines go to the rows whose names match; a name nobody asked for is dropped.
  function spread(text: string): boolean {
    const got = envFill(text, fields.map((f) => f.name));
    if (!got.filled.length) return false;
    setValues((old) => old.map((v, i) => got.values[i] ?? v));
    setPasted(
      got.skipped
        ? t("secret.pasted.skipped", { names: got.filled.join(" "), count: got.skipped })
        : t("secret.pasted", { names: got.filled.join(" ") }),
    );
    return true;
  }

  function onPaste(e: ClipboardEvent<HTMLInputElement>) {
    const text = e.clipboardData.getData("text/plain");
    if (fields.length > 1 && looksLikeEnv(text) && spread(text)) e.preventDefault();
  }

  async function fromClipboard() {
    try {
      const text = await readClipboard();
      if (!spread(text)) setPasted(t("secret.pasted.none"));
    } catch {
      // No clipboard reading here (a browser that will not, or no permission): ⌘V still spreads.
      const empty = values.findIndex((v) => !v);
      inputs.current[empty < 0 ? 0 : empty]?.focus();
      setPasted(t("secret.pasted.fallback"));
    }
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
            onClick={() => setAskClose(true)}
          >
            <X size={14} />
          </button>
        </div>
        <div className="secret-for">{forLine}</div>
        <div className={"secret-fields" + (fields.length > 1 ? " is-pairs" : "")}>
          {fields.length > 1 ? (
            <div className="secret-paste-bar">
              <button type="button" className="ghost sm" onClick={() => void fromClipboard()}>
                <Clipboard size={13} />
                {t("secret.paste")}
              </button>
            </div>
          ) : null}
          {card.user ? (
            <label className="secret-field">
              <span className="secret-flabel">{t("secret.id")}</span>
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
          {fields.map((f, i) => (
            <label className="secret-field" key={f.name}>
              {login ? (
                <span className="secret-flabel">{t("secret.password")}</span>
              ) : (
                <span className="secret-label"><code>{f.name}</code></span>
              )}
              <span className="secret-input">
                <input
                  ref={(el) => {
                    inputs.current[i] = el;
                  }}
                  className={"textin" + (login ? "" : " mono")}
                  type={shown[i] ? "text" : "password"}
                  value={values[i]}
                  autoComplete={login ? "current-password" : "off"}
                  spellCheck={false}
                  aria-label={login ? t("secret.password") : f.name}
                  onPaste={onPaste}
                  onChange={(e) => {
                    const next = e.target.value;
                    setValues((old) => old.map((v, j) => (j === i ? next : v)));
                  }}
                />
                <button
                  type="button"
                  className="secret-eye"
                  aria-label={shown[i] ? t("secret.hide") : t("secret.show")}
                  title={shown[i] ? t("secret.hide") : t("secret.show")}
                  onClick={() => setShown((old) => old.map((s, j) => (j === i ? !s : s)))}
                >
                  {shown[i] ? <EyeOff /> : <Eye />}
                </button>
              </span>
            </label>
          ))}
          {pasted ? <p className="secret-pasted" role="status">{pasted}</p> : null}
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
        <button type="button" className="secret-deny" disabled={sending} onClick={() => setAskClose(true)}>
          {t("secret.deny")}
        </button>
        <button type="submit" className="choice-submit" disabled={!ready}>
          {t("secret.send")}
        </button>
      </div>
      {askClose ? (
        <CloseCardDialog
          cardId={card.id}
          onCancel={() => setAskClose(false)}
          onClose={(note) => {
            setAskClose(false);
            void answer(true, note);
          }}
        />
      ) : null}
    </form>
  );
}
