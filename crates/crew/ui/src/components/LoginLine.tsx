import { useEffect, useRef, useState } from "react";
import { api, type LoginScreen } from "../api";
import { useT } from "../LocaleContext";
import { Modal } from "./Modal";

/** Crew's line that a bot's CLI needs a login, and the login it runs. */
export function LoginLine({
  agent,
  text,
  done,
  flash = false,
  id,
}: {
  /** The chat's bot: its CLI is the one to sign in. None in a side chat. */
  agent: string | null;
  text: string;
  done: boolean;
  flash?: boolean;
  id: string;
}) {
  const t = useT();
  const [open, setOpen] = useState(false);
  return (
    <div className={"sys-note login-line" + (done ? " is-done" : "") + (flash ? " flash" : "")} data-msg-id={id}>
      <span>{text}</span>
      {!done && agent ? (
        <button type="button" className="primary sm login-line-go" onClick={() => setOpen(true)}>
          {t("login.go")}
        </button>
      ) : null}
      {open && agent ? <LoginDialog agent={agent} onClose={() => setOpen(false)} /> : null}
    </div>
  );
}

const KEYS: [string, string][] = [
  ["Enter", "\r"],
  ["↑", "\x1b[A"],
  ["↓", "\x1b[B"],
  ["Esc", "\x1b"],
];

const URL_RE = /(https?:\/\/[^\s]+)/g;

/** The screen's text, with its links pressable: the login's page opens from there. */
export function screenParts(text: string): { text: string; url: boolean }[] {
  return text
    .split(URL_RE)
    .filter((part) => part !== "")
    .map((part) => ({ text: part, url: /^https?:\/\//.test(part) }));
}

/**
 * The login running in Crew's pty: its screen, and keys to type into it. The
 * screen is drawn as it comes and kept nowhere.
 */
export function LoginDialog({ agent, onClose }: { agent: string; onClose: () => void }) {
  const t = useT();
  const [screen, setScreen] = useState<LoginScreen | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [typed, setTyped] = useState("");
  const started = useRef(false);

  useEffect(() => {
    let alive = true;
    const tick = async () => {
      try {
        const next = await api.loginScreen(agent);
        if (alive) setScreen(next);
      } catch (err) {
        if (alive) setError(String(err));
      }
    };
    if (!started.current) {
      started.current = true;
      api.loginStart(agent).then(tick, (err) => setError(String(err)));
    }
    const iv = window.setInterval(() => void tick(), 400);
    return () => {
      alive = false;
      window.clearInterval(iv);
    };
  }, [agent]);

  const state = screen?.state ?? "none";
  useEffect(() => {
    if (state !== "done") return;
    const id = window.setTimeout(onClose, 1200);
    return () => window.clearTimeout(id);
  }, [state, onClose]);

  const send = (data: string) => {
    void api.loginInput(agent, data).catch((err) => setError(String(err)));
  };
  const running = state === "running";
  const status =
    state === "done"
      ? t("login.done")
      : state === "failed"
        ? t("login.failed")
        : state === "cancelled"
          ? t("login.cancelled")
          : t("login.running");

  return (
    <Modal open title={t("login.title")} onClose={onClose} className="login-dialog">
      <p className="login-hint">{status}</p>
      <pre className="login-screen" aria-live="polite">
        {screenParts(screen?.text ?? "").map((part, i) =>
          part.url ? (
            <a
              key={i}
              href={part.text}
              onClick={(e) => {
                e.preventDefault();
                void api.openUrl(part.text);
              }}
            >
              {part.text}
            </a>
          ) : (
            <span key={i}>{part.text}</span>
          ),
        )}
      </pre>
      {error ? <p className="login-error">{error}</p> : null}
      <form
        className="login-type"
        onSubmit={(e) => {
          e.preventDefault();
          send(typed + "\r");
          setTyped("");
        }}
      >
        <input
          type="text"
          value={typed}
          disabled={!running}
          autoComplete="off"
          spellCheck={false}
          placeholder={t("login.typeHint")}
          onChange={(e) => setTyped(e.target.value)}
        />
        <button type="submit" className="primary sm" disabled={!running}>
          {t("login.send")}
        </button>
      </form>
      <div className="login-keys">
        {KEYS.map(([label, data]) => (
          <button key={label} type="button" className="ghost sm" disabled={!running} onClick={() => send(data)}>
            {label}
          </button>
        ))}
        <span className="login-keys-gap" />
        {running ? (
          <button type="button" className="ghost sm" onClick={() => void api.loginCancel(agent)}>
            {t("login.cancel")}
          </button>
        ) : state !== "done" ? (
          <button
            type="button"
            className="ghost sm"
            onClick={() => {
              setError(null);
              api.loginStart(agent).catch((err) => setError(String(err)));
            }}
          >
            {t("login.retry")}
          </button>
        ) : null}
      </div>
    </Modal>
  );
}
