import { useEffect, useState } from "react";
import { errMsg } from "../api";
import { useT } from "../LocaleContext";
import {
  disablePush,
  enablePush,
  pushState,
  pushSupport,
  sendTestPush,
  setPushPreview,
  type PushState,
} from "../webPush";

/**
 * Settings › General on a phone (or another computer's browser): this
 * device's web notifications. Under the Mac's own switches, which decide
 * for every device; this one decides whether this device hears them.
 */
export function WebPushSettings({ active }: { active: boolean }) {
  const t = useT();
  const support = pushSupport();
  const [state, setState] = useState<PushState | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState("");
  const [error, setError] = useState("");
  const denied = typeof Notification !== "undefined" && Notification.permission === "denied";

  useEffect(() => {
    if (!active || support !== "ok") return;
    void pushState().then(setState, (err) => setError(errMsg(err)));
  }, [active, support]);

  async function run(task: () => Promise<PushState>, done = "") {
    setBusy(true);
    setError("");
    setNote("");
    try {
      setState(await task());
      if (done) setNote(done);
    } catch (err) {
      const msg = errMsg(err);
      setError(msg === "denied" ? t("webPush.denied") : msg);
    } finally {
      setBusy(false);
    }
  }

  const on = !!state?.subscribed;
  const why =
    support === "insecure"
      ? t("webPush.insecure")
      : support === "homeScreen"
        ? t("webPush.homeScreen")
        : support === "unsupported"
          ? t("webPush.unsupported")
          : denied
            ? t("webPush.denied")
            : "";

  return (
    <div className="web-push">
      <div className="settings-notify">
        <label className="field" htmlFor="settings-web-push">
          {t("webPush.title")}
        </label>
        <input
          id="settings-web-push"
          type="checkbox"
          role="switch"
          className="switch"
          checked={on}
          disabled={busy || support !== "ok" || (denied && !on)}
          title={on ? t("common.on") : t("common.off")}
          // The permission prompt only comes on a tap, so this runs in the handler.
          onChange={(e) =>
            void run(() => (e.target.checked ? enablePush(state?.preview ?? true) : disablePush()))
          }
        />
      </div>
      <p className="apply-note">{why || t("webPush.hint")}</p>
      {on && state && !state.notifications ? <p className="apply-note web-push-warn">{t("webPush.macOff")}</p> : null}
      {on && state && !state.enabled ? <p className="apply-note web-push-warn">{t("webPush.deviceOff")}</p> : null}
      {on && state ? (
        <>
          <div className="settings-notify">
            <label className="field" htmlFor="settings-web-push-preview">
              {t("webPush.preview")}
            </label>
            <input
              id="settings-web-push-preview"
              type="checkbox"
              role="switch"
              className="switch"
              checked={state.preview}
              disabled={busy}
              title={state.preview ? t("common.on") : t("common.off")}
              onChange={(e) => void run(() => setPushPreview(e.target.checked))}
            />
          </div>
          <p className="apply-note">{t("webPush.previewNote")}</p>
          <div>
            <button
              type="button"
              className="ghost"
              disabled={busy}
              onClick={() => void run(() => sendTestPush(), t("webPush.testSent"))}
            >
              {t("webPush.test")}
            </button>
          </div>
        </>
      ) : null}
      {note ? <p className="apply-note">{note}</p> : null}
      {error ? <p className="field-hint mobile-error">{error}</p> : null}
    </div>
  );
}
