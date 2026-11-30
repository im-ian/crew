import { clockLabel } from "../clock";
import { Lock } from "../icons";
import { useLocale, useT } from "../LocaleContext";
import type { MessageKey } from "../locales";
import type { SecretEvent } from "../types";

const WORD: Record<SecretEvent["kind"], MessageKey> = {
  saved: "secret.event.saved",
  deleted: "secret.event.deleted",
  updated: "secret.event.updated",
  used: "secret.event.used",
  login_ok: "secret.event.loginOk",
  login_failed: "secret.event.loginFailed",
  login_pending: "secret.event.loginPending",
};

/**
 * What stays in a chat about a secret: the site (an account, a login) or the
 * names, and one word. Who may use it, the Keychain copy, where it was used
 * and what was masked wait in the tooltip. Never a value.
 */
export function SecretEventLine({ event }: { event: SecretEvent }) {
  const t = useT();
  const { locale } = useLocale();
  const tip = [
    event.detail,
    event.masked ? t("secret.event.masked", { count: event.masked }) : null,
    event.keychain ? t("secret.storage.keychain") : null,
    event.at ? clockLabel(event.at, locale) : null,
  ]
    .filter(Boolean)
    .join(" · ");
  const tone =
    event.kind === "login_failed" ? " is-fail" : event.kind === "login_pending" ? " is-run" : "";
  return (
    <div className="secret-event-wrap">
      <span className={"secret-event" + tone} title={tip || undefined} tabIndex={tip ? 0 : undefined}>
        <Lock size={13} />
        <span className="secret-event-what">
          {event.site ? (
            <span className="site">{event.site}</span>
          ) : (
            event.names.map((n) => <code key={n}>{n}</code>)
          )}
        </span>
        <span className="dot">·</span>
        <b>{t(WORD[event.kind])}</b>
      </span>
    </div>
  );
}
