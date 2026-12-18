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
import { SettingRow, SettingSwitch, SettingsGroup } from "./Field";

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
    <div className="set-page mobile-settings">
      <SettingsGroup title={t("settings.section.access")}>
        <SettingSwitch
          id="mobile-access-on"
          label={t("mobile.access")}
          checked={on}
          disabled={busy}
          title={on ? t("common.on") : t("common.off")}
          onChange={(e) => {
            setPair(null);
            void run(() => api.mobileSet(e.target.checked));
          }}
          note={t("mobile.accessHint")}
          after={error ? <p className="set-note is-error mobile-error">{error}</p> : null}
        />
        {on && status ? (
          <>
            <SettingRow
              wide
              label={t("mobile.address")}
              note={main ? t("mobile.addressHint") : t("mobile.noTailscale")}
              after={
                <>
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
                  {status.error ? <p className="set-note is-error mobile-error">{status.error}</p> : null}
                </>
              }
            >
              {main ? (
                <div className="mobile-main" title={main.url}>
                  <code className="mobile-main-url">{main.label}</code>
                  <span className="mobile-kind">{kindLabel(main, t)}</span>
                  <CopyButton text={main.url} className="mobile-copy" />
                </div>
              ) : (
                <div className="mobile-main is-empty">{t("mobile.noPhoneAddress")}</div>
              )}
            </SettingRow>
            <SettingSwitch
              id="mobile-https-on"
              label={t("mobile.https")}
              checked={!!status.https?.on}
              disabled={busy}
              title={status.https?.on ? t("common.on") : t("common.off")}
              onChange={(e) => void run(() => api.mobileSetHttps(e.target.checked))}
              note={t("mobile.httpsHint")}
              after={
                status.https?.on && !status.https.url ? (
                  status.https.error ? (
                    <p className="set-note is-error mobile-error">
                      {certsOff(status.https.error) ? t("mobile.httpsCerts") : status.https.error}
                    </p>
                  ) : (
                    <p className="set-note">{t("mobile.httpsWaiting")}</p>
                  )
                ) : null
              }
            />
            {status.https?.on && status.https.url ? (
              <SettingRow wide label={t("mobile.httpsAddress")} note={t("mobile.httpsSteps")}>
                <div className="mobile-main" title={status.https.url}>
                  <code className="mobile-main-url">{status.https.url.replace(/^https:\/\//, "")}</code>
                  <span className="mobile-kind">https</span>
                  <CopyButton text={status.https.url} className="mobile-copy" />
                </div>
              </SettingRow>
            ) : null}
          </>
        ) : null}
      </SettingsGroup>
      {on && status ? (
        <>
          <SettingsGroup title={t("settings.section.security")}>
            <PasswordField status={status} busy={busy} run={run} />
          </SettingsGroup>
          <SettingsGroup title={t("settings.section.devices")}>
            <SettingRow
              wide={!!pair}
              label={t("mobile.pair")}
              note={status.password ? t("mobile.pairHintPassword") : t("mobile.pairHint")}
            >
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
                  className="ghost settings-action"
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
            </SettingRow>
            <SettingRow
              wide={status.devices.length > 0}
              label={t("mobile.devices")}
              note={status.devices.length ? null : t("mobile.noDevices")}
            >
              {status.devices.length ? (
                <ul className="mobile-devices">
                  {status.devices.map((d) => (
                    <li key={d.id}>
                      {/* The name, cut short when long, and when it was last used under it. */}
                      <div className="mobile-device-who">
                        <span className="mobile-device-name" title={d.name}>
                          {d.name}
                        </span>
                        <small>{new Date((d.lastSeen || d.created) * 1000).toLocaleString()}</small>
                      </div>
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
              ) : null}
            </SettingRow>
          </SettingsGroup>
        </>
      ) : null}
    </div>
  );
}

/** At least this many characters; the daemon says the same. */
export const PASSWORD_MIN = 6;

/**
 * The connection password: a switch like every other setting. Turning it on
 * with none set asks for one (twice); with one saved it turns on as it was.
 * Off keeps the saved one. Turning it on or changing it offers to disconnect
 * the phones connected now, so each one gives the password.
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
  const saved = !!status.passwordSaved;
  // What the small form under the switch is for, if it is open.
  const [mode, setMode] = useState<null | "new" | "change" | "resume">(null);
  const [password, setPassword] = useState("");
  const [again, setAgain] = useState("");
  const [drop, setDrop] = useState(false);
  const devices = status.devices.length;

  function close() {
    setMode(null);
    setPassword("");
    setAgain("");
    setDrop(false);
  }

  function toggle(next: boolean) {
    if (!next) {
      const pending = mode !== null && mode !== "change";
      close();
      if (on && !pending) void run(() => api.mobilePassword(null, false, false));
      return;
    }
    if (!saved) return setMode("new");
    // With phones connected, ask whether they go; with none, just turn it on.
    if (devices) return setMode("resume");
    void run(() => api.mobilePassword(null, true, false));
  }

  const asks = mode === "new" || mode === "change";
  const short = password.length > 0 && [...password].length < PASSWORD_MIN;
  const differ = again.length > 0 && again !== password;
  const ready = asks ? [...password].length >= PASSWORD_MIN && again === password : mode === "resume";
  const hint = on ? t("mobile.passwordHintOn") : saved ? t("mobile.passwordHintSaved") : t("mobile.passwordHint");

  return (
    <SettingSwitch
      id="mobile-password-on"
      label={t("mobile.password")}
      checked={on || mode === "new" || mode === "resume"}
      disabled={busy}
      title={on ? t("common.on") : t("common.off")}
      onChange={(e) => toggle(e.target.checked)}
      note={hint}
      after={
        <>
          {on && mode === null ? (
            <button type="button" className="ghost sm mobile-password-change set-after" disabled={busy} onClick={() => setMode("change")}>
              {t("mobile.passwordChange")}
            </button>
          ) : null}
          {mode ? (
        <form
          className="mobile-password-form"
          onSubmit={(e) => {
            e.preventDefault();
            if (!ready || busy) return;
            void run(async () => {
              const next = await api.mobilePassword(asks ? password : null, true, drop);
              close();
              return next;
            });
          }}
        >
          {asks ? (
            <>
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
            </>
          ) : null}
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
              {asks ? t("mobile.passwordSave") : t("mobile.passwordTurnOn")}
            </button>
          </div>
        </form>
      ) : null}
        </>
      }
    />
  );
}

/** The tag beside an address: what it is, and for a loopback one that only this Mac opens it. */
function kindLabel(a: Address, t: ReturnType<typeof useT>): string {
  if (a.kind === "dns") return t("mobile.kindDns");
  if (a.kind === "ip") return t("mobile.kindIp");
  return t("mobile.kindLocal");
}
