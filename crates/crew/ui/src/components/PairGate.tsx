import { useEffect, useState, useSyncExternalStore, type ReactNode } from "react";
import { useT } from "../LocaleContext";
import { splashDone } from "../splash";
import {
  checkSession,
  getPairState,
  getUnpairedReason,
  pairCodeFromUrl,
  pairDevice,
  subscribePair,
  withoutPairCode,
  type PairResult,
} from "../web";

/**
 * On a phone, the app once this device is paired, and the code form until
 * then. A QR from the laptop opens with the code in the address, and that
 * code is tried first. Any call that comes back 401 later, such as after the
 * pairing was removed on the laptop, brings the form back.
 */
export function PairGate({ children }: { children: ReactNode }) {
  const state = useSyncExternalStore(subscribePair, getPairState);
  const [checked, setChecked] = useState(false);
  const [first, setFirst] = useState<{ result: PairResult; code: string } | null>(null);

  useEffect(() => {
    let gone = false;
    void (async () => {
      const code = pairCodeFromUrl(window.location.href);
      if (code) {
        window.history.replaceState(null, "", withoutPairCode(window.location.href));
        const result = await pairDevice(code);
        // Asked for the password: the QR's code is kept for that try.
        if (!gone && result !== "paired") setFirst({ result, code });
      }
      // A laptop that does not answer is the connection banner's to show,
      // inside the app.
      if (getPairState() === "unknown") await checkSession();
      if (!gone) setChecked(true);
    })();
    return () => {
      gone = true;
    };
  }, []);

  if (state === "unpaired") return <PairScreen first={first} />;
  if (state !== "paired" && !checked) return null;
  return <>{children}</>;
}

function PairScreen({ first }: { first: { result: PairResult; code: string } | null }) {
  const t = useT();
  const reason = useSyncExternalStore(subscribePair, getUnpairedReason);
  // The phone has to be connected first: nothing is loading, so the splash goes.
  useEffect(() => splashDone(), []);
  const [code, setCode] = useState("");
  const [password, setPassword] = useState("");
  // The laptop asked for its password: the code stays, and the password is next.
  const [asked, setAsked] = useState(false);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<PairResult | null>(null);

  useEffect(() => {
    if (!first) return;
    if (first.result === "needPassword") {
      setCode(first.code);
      setAsked(true);
      setResult(null);
    } else {
      setResult(first.result);
    }
  }, [first]);

  async function submit() {
    if (busy || !code.trim() || (asked && !password)) return;
    setBusy(true);
    const next = await pairDevice(code, asked ? password : undefined);
    setBusy(false);
    if (next === "paired") return;
    if (next === "needPassword") {
      setAsked(true);
      setResult(null);
      return;
    }
    // A wrong code or a spent one: back to the code, and its password again.
    if (next === "wrong") {
      setAsked(false);
      setPassword("");
    }
    setResult(next);
  }

  return (
    <div className="pair-screen" role="main">
      <form
        className="pair-card"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        <h1 className="pair-title">{t("pair.title")}</h1>
        <p className="pair-note">{asked ? t("pair.passwordNote") : t("pair.note")}</p>
        {asked ? (
          <>
            <label className="pair-label" htmlFor="pair-password">
              {t("pair.password")}
            </label>
            <input
              id="pair-password"
              type="password"
              className="textin pair-input is-password"
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              autoComplete="current-password"
              autoCapitalize="off"
              autoCorrect="off"
              spellCheck={false}
              autoFocus
            />
          </>
        ) : (
          <>
            <label className="pair-label" htmlFor="pair-code">
              {t("pair.code")}
            </label>
            <input
              id="pair-code"
              className="textin pair-input"
              value={code}
              onChange={(e) => setCode(e.target.value)}
              autoComplete="one-time-code"
              autoCapitalize="characters"
              autoCorrect="off"
              spellCheck={false}
              autoFocus
            />
          </>
        )}
        {result || reason === "expired" ? (
          <p className="pair-error" role="alert">
            {result ? pairMessage(result, t) : t("pair.expired")}
          </p>
        ) : null}
        <button
          type="submit"
          className="primary pair-submit"
          disabled={busy || !code.trim() || (asked && !password)}
        >
          {busy ? t("pair.busy") : t("pair.submit")}
        </button>
      </form>
    </div>
  );
}

/** What the screen says of a try that did not connect. */
export function pairMessage(result: PairResult, t: ReturnType<typeof useT>): string | null {
  if (result === "wrong") return t("pair.wrong");
  if (result === "tooMany") return t("pair.tooMany");
  if (result === "unreachable") return t("pair.unreachable");
  if (result === "paired" || result === "needPassword") return null;
  if ("wrongPassword" in result) {
    return result.wait > 0
      ? t("pair.passwordWrongWait", { time: waitText(result.wait, t) })
      : t("pair.passwordWrong");
  }
  if ("passwordWait" in result) return t("pair.passwordWait", { time: waitText(result.passwordWait, t) });
  return t("pair.failed", { error: result.error });
}

/** Seconds as the screen says them: 30초, 2분, 1시간. */
export function waitText(seconds: number, t: ReturnType<typeof useT>): string {
  if (seconds < 60) return t("pair.seconds", { n: String(Math.max(1, Math.ceil(seconds))) });
  if (seconds < 3600) return t("pair.minutes", { n: String(Math.ceil(seconds / 60)) });
  return t("pair.hours", { n: String(Math.ceil(seconds / 3600)) });
}
