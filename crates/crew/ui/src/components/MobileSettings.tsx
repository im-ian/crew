import { useEffect, useState } from "react";
import { api, errMsg } from "../api";
import { useT } from "../LocaleContext";
import {
  certsOff,
  minutesSeconds,
  phoneAddresses,
  type Address,
  type MobilePair,
  type MobileStatus,
} from "../mobileAccess";
import { CopyButton } from "./CopyButton";
import { Field } from "./Field";
import { Seg } from "./Seg";

/**
 * Mobile access: Crew's UI and commands on this Mac's Tailscale address, for
 * a phone paired with a short code. Off until turned on here.
 */
export function MobileSettings({ active }: { active: boolean }) {
  const t = useT();
  const [status, setStatus] = useState<MobileStatus | null>(null);
  const [pair, setPair] = useState<(MobilePair & { until: number }) | null>(null);
  const [now, setNow] = useState(Date.now());
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function run(task: () => Promise<MobileStatus | void>) {
    setBusy(true);
    setError("");
    try {
      const next = await task();
      if (next) setStatus(next);
    } catch (err) {
      setError(errMsg(err));
    } finally {
      setBusy(false);
    }
  }

  useEffect(() => {
    if (!active) return;
    void run(() => api.mobileStatus());
  }, [active]);

  // The code's countdown, and the device list once a phone pairs with it.
  useEffect(() => {
    if (!pair) return;
    const tick = window.setInterval(() => setNow(Date.now()), 1000);
    const poll = window.setInterval(() => {
      void api
        .mobileStatus()
        .then(setStatus)
        .catch(() => {});
    }, 3000);
    return () => {
      window.clearInterval(tick);
      window.clearInterval(poll);
    };
  }, [pair]);

  const paired = status?.devices.length ?? 0;
  useEffect(() => {
    // A phone used the code: it is spent.
    setPair(null);
  }, [paired]);

  const left = pair ? (pair.until - now) / 1000 : 0;
  useEffect(() => {
    if (pair && left <= 0) setPair(null);
  }, [pair, left]);

  const on = !!status?.enabled;
  const { main, others } = phoneAddresses(status?.urls ?? []);
  const { m, s } = minutesSeconds(left);

  return (
    <div className="form-stack mobile-settings">
      <Field label={t("mobile.access")} hint={t("mobile.accessHint")}>
        <Seg
          value={on ? "on" : "off"}
          options={[
            { value: "on", label: t("templateEdit.on") },
            { value: "off", label: t("templateEdit.off") },
          ]}
          onChange={(v) => {
            setPair(null);
            void run(() => api.mobileSet(v === "on"));
          }}
        />
      </Field>
      {error ? <p className="field-hint mobile-error">{error}</p> : null}
      {on && status ? (
        <>
          <Field label={t("mobile.address")} hint={main ? t("mobile.addressHint") : t("mobile.noTailscale")}>
            {main ? (
              <div className="mobile-main" title={main.url}>
                <code className="mobile-main-url">{main.label}</code>
                <span className="mobile-kind">{kindLabel(main, t)}</span>
                <CopyButton text={main.url} className="mobile-copy" />
              </div>
            ) : (
              <div className="mobile-main is-empty">{t("mobile.noPhoneAddress")}</div>
            )}
          </Field>
          {others.length ? (
            <details className="mobile-others" open={!main}>
              <summary>{t("mobile.otherAddresses", { n: others.length })}</summary>
              <ul>
                {others.map((a) => (
                  <li key={a.url} className={a.kind === "local" ? "is-local" : undefined} title={a.url}>
                    <span className="mobile-kind">{kindLabel(a, t)}</span>
                    <code>{a.label}</code>
                    <CopyButton text={a.url} className="mobile-copy" />
                  </li>
                ))}
              </ul>
            </details>
          ) : null}
          {status.error ? <p className="field-hint mobile-error">{status.error}</p> : null}
          <Field label={t("mobile.https")} hint={t("mobile.httpsHint")}>
            <Seg
              value={status.https?.on ? "on" : "off"}
              options={[
                { value: "on", label: t("templateEdit.on") },
                { value: "off", label: t("templateEdit.off") },
              ]}
              onChange={(v) => void run(() => api.mobileSetHttps(v === "on"))}
            />
          </Field>
          {status.https?.on ? (
            status.https.url ? (
              <Field label={t("mobile.httpsAddress")} hint={t("mobile.httpsSteps")}>
                <div className="mobile-main" title={status.https.url}>
                  <code className="mobile-main-url">{status.https.url.replace(/^https:\/\//, "")}</code>
                  <span className="mobile-kind">https</span>
                  <CopyButton text={status.https.url} className="mobile-copy" />
                </div>
              </Field>
            ) : status.https.error ? (
              <p className="field-hint mobile-error">
                {certsOff(status.https.error) ? t("mobile.httpsCerts") : status.https.error}
              </p>
            ) : (
              <p className="field-hint">{t("mobile.httpsWaiting")}</p>
            )
          ) : null}
          <PasswordField status={status} busy={busy} run={run} />
          <Field label={t("mobile.pair")} hint={status.password ? t("mobile.pairHintPassword") : t("mobile.pairHint")}>
            {pair ? (
              <div className="mobile-pair">
                <div
                  className="mobile-qr"
                  aria-label={t("mobile.qr")}
                  // The daemon draws it from the address; it holds no input.
                  dangerouslySetInnerHTML={{ __html: pair.qrSvg }}
                />
                <div className="mobile-code">
                  <b>{pair.code}</b>
                  <small>{t("mobile.expires", { m: String(m), s: String(s).padStart(2, "0") })}</small>
                </div>
              </div>
            ) : (
              <button
                type="button"
                className="ghost"
                disabled={busy}
                onClick={() =>
                  void run(async () => {
                    const next = await api.mobilePair();
                    setNow(Date.now());
                    setPair({ ...next, until: Date.now() + next.expiresIn * 1000 });
                  })
                }
              >
                {t("mobile.newCode")}
              </button>
            )}
          </Field>
          <Field label={t("mobile.devices")}>
            {status.devices.length ? (
              <ul className="mobile-devices">
                {status.devices.map((d) => (
                  <li key={d.id}>
                    <span>{d.name}</span>
                    <small>{new Date((d.lastSeen || d.created) * 1000).toLocaleString()}</small>
                    {d.push ? (
                      <label className="mobile-device-push" title={t("webPush.title")}>
                        <input
                          type="checkbox"
                          role="switch"
                          className="switch"
                          checked={d.push.enabled}
                          disabled={busy}
                          aria-label={`${d.name}: ${t("webPush.title")}`}
                          onChange={(e) => void run(() => api.mobileDevicePush(d.id, e.target.checked))}
                        />
                        <small>{d.push.enabled ? t("mobile.devicePushOn") : t("mobile.devicePushOff")}</small>
                      </label>
                    ) : (
                      <small className="mobile-device-push is-none">{t("mobile.devicePushNone")}</small>
                    )}
                    <button
                      type="button"
                      className="ghost sm"
                      disabled={busy}
                      onClick={() => void run(() => api.mobileRevoke(d.id))}
                    >
                      {t("mobile.revoke")}
                    </button>
                  </li>
                ))}
              </ul>
            ) : (
              <p className="field-hint">{t("mobile.noDevices")}</p>
            )}
          </Field>
        </>
      ) : null}
    </div>
  );
}

/** At least this many characters; the daemon says the same. */
export const PASSWORD_MIN = 6;

/**
 * The connection password: off, or on with a way to change it. Turning it on
 * or changing it opens a small form, with a choice to disconnect the phones
 * connected now so each one gives the new password.
 */
function PasswordField({
  status,
  busy,
  run,
}: {
  status: MobileStatus;
  busy: boolean;
  run: (task: () => Promise<MobileStatus | void>) => Promise<void>;
}) {
  const t = useT();
  const on = !!status.password;
  const [editing, setEditing] = useState(false);
  const [password, setPassword] = useState("");
  const [again, setAgain] = useState("");
  const [drop, setDrop] = useState(false);
  const devices = status.devices.length;

  function close() {
    setEditing(false);
    setPassword("");
    setAgain("");
    setDrop(false);
  }

  const short = password.length > 0 && [...password].length < PASSWORD_MIN;
  const differ = again.length > 0 && again !== password;
  const ready = [...password].length >= PASSWORD_MIN && again === password;

  return (
    <Field label={t("mobile.password")} hint={on ? t("mobile.passwordHintOn") : t("mobile.passwordHint")}>
      <div className="mobile-password-row">
        <Seg
          value={on || editing ? "on" : "off"}
          options={[
            { value: "on", label: t("templateEdit.on") },
            { value: "off", label: t("templateEdit.off") },
          ]}
          onChange={(v) => {
            if (v === "on") {
              if (!on) setEditing(true);
              return;
            }
            if (editing && !on) return close();
            close();
            void run(() => api.mobilePassword(null, false));
          }}
        />
        {on && !editing ? (
          <button type="button" className="ghost sm" disabled={busy} onClick={() => setEditing(true)}>
            {t("mobile.passwordChange")}
          </button>
        ) : null}
      </div>
      {editing ? (
        <form
          className="mobile-password-form"
          onSubmit={(e) => {
            e.preventDefault();
            if (!ready || busy) return;
            void run(async () => {
              const next = await api.mobilePassword(password, drop);
              close();
              return next;
            });
          }}
        >
          <input
            type="password"
            className="textin"
            aria-label={on ? t("mobile.passwordNew") : t("mobile.password")}
            placeholder={on ? t("mobile.passwordNew") : t("mobile.password")}
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            autoComplete="new-password"
            autoFocus
          />
          <input
            type="password"
            className="textin"
            aria-label={t("mobile.passwordAgain")}
            placeholder={t("mobile.passwordAgain")}
            value={again}
            onChange={(e) => setAgain(e.target.value)}
            autoComplete="new-password"
          />
          {short ? <p className="field-hint mobile-error">{t("mobile.passwordShort", { n: String(PASSWORD_MIN) })}</p> : null}
          {!short && differ ? <p className="field-hint mobile-error">{t("mobile.passwordDiffer")}</p> : null}
          {devices ? (
            <label className="mobile-password-drop">
              <input type="checkbox" checked={drop} onChange={(e) => setDrop(e.target.checked)} />
              <span>{t("mobile.passwordDrop", { n: String(devices) })}</span>
            </label>
          ) : null}
          <div className="mobile-password-actions">
            <button type="button" className="ghost sm" onClick={close}>
              {t("mobile.passwordCancel")}
            </button>
            <button type="submit" className="primary sm" disabled={!ready || busy}>
              {t("mobile.passwordSave")}
            </button>
          </div>
        </form>
      ) : null}
    </Field>
  );
}

/** The tag beside an address: what it is, and for a loopback one that only this Mac opens it. */
function kindLabel(a: Address, t: ReturnType<typeof useT>): string {
  if (a.kind === "dns") return t("mobile.kindDns");
  if (a.kind === "ip") return t("mobile.kindIp");
  return t("mobile.kindLocal");
}
