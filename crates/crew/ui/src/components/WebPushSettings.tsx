import { useEffect, useState } from "react";
import { errMsg } from "../api";
import { useT } from "../LocaleContext";
import { SettingSwitch } from "./Field";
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
      <SettingSwitch
        id="settings-web-push"
        label={t("webPush.title")}
        checked={on}
        disabled={busy || support !== "ok" || (denied && !on)}
        title={on ? t("common.on") : t("common.off")}
        // The permission prompt only comes on a tap, so this runs in the handler.
        onChange={(e) =>
          void run(() => (e.target.checked ? enablePush(state?.preview ?? true) : disablePush()))
        }
        note={why || t("webPush.hint")}
        after={
          <>
            {on && state && !state.notifications ? <p className="set-note web-push-warn">{t("webPush.macOff")}</p> : null}
            {on && state && !state.enabled ? <p className="set-note web-push-warn">{t("webPush.deviceOff")}</p> : null}
            {note ? <p className="set-note">{note}</p> : null}
            {error ? <p className="set-note is-error">{error}</p> : null}
          </>
        }
      />
      {on && state ? (
        <SettingSwitch
          id="settings-web-push-preview"
          label={t("webPush.preview")}
          checked={state.preview}
          disabled={busy}
          title={state.preview ? t("common.on") : t("common.off")}
          onChange={(e) => void run(() => setPushPreview(e.target.checked))}
          note={t("webPush.previewNote")}
          after={
            <button
              type="button"
              className="ghost sm set-after"
              disabled={busy}
              onClick={() => void run(() => sendTestPush(), t("webPush.testSent"))}
            >
              {t("webPush.test")}
            </button>
          }
        />
      ) : null}
    </div>
  );
}
