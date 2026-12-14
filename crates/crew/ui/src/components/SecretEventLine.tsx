import { clockLabel } from "../clock";
import { ChevronDown, Lock } from "../icons";
import { useLocale, useT } from "../LocaleContext";
import type { MessageKey } from "../locales";
import { koWith } from "../koParticle";
import type { SecretEvent, SecretUseLine } from "../types";

const WORD: Record<SecretEvent["kind"], MessageKey> = {
  saved: "secret.event.saved",
  deleted: "secret.event.deleted",
  updated: "secret.event.updated",
  used: "secret.event.used",
  login_ok: "secret.event.loginOk",
  login_failed: "secret.event.loginFailed",
  login_pending: "secret.event.loginPending",
};
const AS_USER: Partial<Record<SecretEvent["kind"], MessageKey>> = {
  login_ok: "secret.event.loginOkAs",
  login_failed: "secret.event.loginFailedAs",
  login_pending: "secret.event.loginPendingAs",
};
const REASON: Record<NonNullable<SecretEvent["reason"]>, MessageKey> = {
  wrong_credentials: "secret.reason.wrongCredentials",
  needs_2fa: "secret.reason.needs2fa",
  captcha: "secret.reason.captcha",
  timeout: "secret.reason.timeout",
  site_error: "secret.reason.siteError",
  unknown: "secret.reason.unknown",
};
const STATE: Record<SecretUseLine["state"], MessageKey> = {
  ok: "secret.use.ok",
  failed: "secret.use.failed",
  running: "secret.use.running",
};

/** A command as it ran, each value's place shown as its name. */
function Command({ text }: { text: string }) {
  const parts = text.split(/(\{\{[A-Z0-9_]+\}\})/g);
  return (
    <code>
      {parts.map((p, i) => {
        const m = /^\{\{([A-Z0-9_]+)\}\}$/.exec(p);
        return m ? (
          <span key={i} className="cmd-pill">
            <Lock size={10} />
            {m[1]}
          </span>
        ) : (
          p
        );
      })}
    </code>
  );
}

/**
 * What stays in a chat about a secret: the site and id (an account, a login)
 * or the names, and a word. A use opens to what ran, each with 성공 · 실패 ·
 * 진행 중; a failed login opens to why, in a line. Never a value.
 */
export function SecretEventLine({ event }: { event: SecretEvent }) {
  const t = useT();
  const { locale } = useLocale();
  const asUser = event.user ? AS_USER[event.kind] : undefined;
  const word = asUser
    ? t(asUser, { user: locale === "ko" ? (event.user ?? "") + koWith(event.user ?? "") : (event.user ?? "") })
    : t(WORD[event.kind]);
  const tip = [
    event.detail,
    event.masked ? t("secret.event.masked", { count: event.masked }) : null,
    event.keychain ? t("secret.event.keychain") : null,
    event.at ? clockLabel(event.at, locale) : null,
  ]
    .filter(Boolean)
    .join(" · ");
  const tone =
    event.kind === "login_failed" ? " is-fail" : event.kind === "login_pending" ? " is-run" : "";
  const uses = event.kind === "used" ? (event.uses ?? []) : [];
  const reason = event.kind === "login_failed" && event.reason ? t(REASON[event.reason]) : "";

  const line = (
    <>
      <Lock size={13} />
      <span className="secret-event-what">
        {event.site ? <span className="site">{event.site}</span> : event.names.map((n) => <code key={n}>{n}</code>)}
      </span>
      <span className="dot">·</span>
      <b>{word}</b>
    </>
  );

  if (uses.length || reason) {
    return (
      <details className="secret-event-wrap is-open-able">
        <summary className={"secret-event" + tone}>
          {line}
          <ChevronDown size={12} className="secret-event-chev" />
        </summary>
        {reason ? (
          <p className="secret-reason" title={event.reason_text ?? undefined}>
            {reason}
          </p>
        ) : (
          <ol className="secret-uses">
            {uses.map((u, i) => (
              <li className="secret-use" key={i}>
                <div className="secret-use-top">
                  <span className="secret-use-at">{clockLabel(u.at, locale)}</span>
                  <span className="secret-use-where">{u.target}</span>
                  <span
                    className={"secret-use-badge is-" + u.state}
                    title={[u.note, u.masked ? t("secret.event.masked", { count: u.masked }) : null].filter(Boolean).join(" · ") || undefined}
                  >
                    {t(STATE[u.state])}
                  </span>
                </div>
                {u.command ? (
                  <div className="secret-use-cmd">
                    <Command text={u.command} />
                  </div>
                ) : null}
              </li>
            ))}
          </ol>
        )}
      </details>
    );
  }

  return (
    <div className="secret-event-wrap">
      <span className={"secret-event" + tone} title={tip || undefined} tabIndex={tip ? 0 : undefined}>
        {line}
      </span>
    </div>
  );
}
