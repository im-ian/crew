import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type SyntheticEvent } from "react";
import { createPortal } from "react-dom";
import { api, type LoginScreen } from "../api";
import { useT } from "../LocaleContext";
import { Check, CircleX, ExternalLink, LoaderCircle } from "../icons";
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

/** What a sign-in page's address says about itself, on any of the CLIs. */
const LOGIN_URL = /auth|login|signin|sign-in|device|activate|sso/i;

const stop = (e: SyntheticEvent) => e.stopPropagation();

/**
 * A line that goes on with the address above it: one unbroken run, or a first
 * word with an address's marks in it. "Paste code here" is neither.
 */
const URL_REST = /^\S+\s*$|^\S*[%&=?/+]/;

/** The login's pty is this wide (`COLS` in login.rs). */
const COLS = 100;

/**
 * The sign-in page on the screen, for the button. Other links stay on the
 * screen only: a CLI's own server on this computer (`localhost`), a help page,
 * and an address the CLI itself broke over two lines, which would open wrong.
 */
export function loginUrl(text: string): string | null {
  const lines = text.split("\n");
  for (const [i, line] of lines.entries()) {
    for (const [found] of line.matchAll(URL_RE)) {
      const cut = line.length >= COLS - 2 && line.length <= COLS && line.endsWith(found) && URL_REST.test(lines[i + 1] ?? "");
      if (cut) continue;
      const url = found.replace(/[.,;:!?)\]}>'"]+$/, "");
      if (!URL.canParse(url)) continue;
      const { hostname } = new URL(url);
      if (hostname === "localhost" || hostname === "127.0.0.1" || hostname === "[::1]") continue;
      if (LOGIN_URL.test(url)) return url;
    }
  }
  return null;
}

/**
 * How many times a login was asked for, by bot. A window given up while its
 * login was starting stops it once it has started, unless one opened since.
 */
const asks = new Map<string, number>();

/**
 * The login running in Crew's pty: its screen, and keys to type into it. The
 * screen is drawn as it comes and kept nowhere. The browser is the way most
 * CLIs sign in, so its button is the main one; the keys stay for a code to
 * paste and for a CLI that asks on its own screen.
 */
export function LoginDialog({ agent, onClose }: { agent: string; onClose: () => void }) {
  const t = useT();
  const [screen, setScreen] = useState<LoginScreen | null>(null);
  // Until the login has started, the screen is the last one's.
  const [starting, setStarting] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [typed, setTyped] = useState("");
  const started = useRef(false);
  const givenUp = useRef(false);
  const box = useRef<HTMLPreElement>(null);
  const atEnd = useRef(true);
  const inputId = useId();

  const begin = useCallback(async () => {
    const ask = (asks.get(agent) ?? 0) + 1;
    asks.set(agent, ask);
    setStarting(true);
    setError(null);
    try {
      await api.loginStart(agent);
      if (givenUp.current) {
        if (asks.get(agent) === ask) await api.loginCancel(agent);
        return;
      }
      setScreen(await api.loginScreen(agent));
    } catch (err) {
      setError(String(err));
    } finally {
      setStarting(false);
    }
  }, [agent]);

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
      void begin();
    }
    const iv = window.setInterval(() => void tick(), 400);
    return () => {
      alive = false;
      window.clearInterval(iv);
    };
  }, [agent, begin]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.isComposing) return;
      e.preventDefault();
      e.stopPropagation();
      onClose();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);

  const last = screen?.state ?? "none";
  const state = starting ? "none" : last === "none" && error ? "failed" : last;
  const text = starting ? "" : (screen?.text ?? "").trimEnd();
  // Done with nothing drawn: the CLI was signed in already and never ran.
  const already = state === "done" && !text;
  useEffect(() => {
    if (state !== "done") return;
    const id = window.setTimeout(onClose, already ? 2400 : 1200);
    return () => window.clearTimeout(id);
  }, [state, already, onClose]);

  // What the CLI asks is its last line: follow it, unless the user scrolled up.
  useLayoutEffect(() => {
    if (box.current && atEnd.current) box.current.scrollTop = box.current.scrollHeight;
  }, [text]);

  const send = (data: string) => {
    void api.loginInput(agent, data).catch((err) => setError(String(err)));
  };
  const running = state === "running";
  const step = running ? screen?.step : undefined;
  // Before the CLI is up, and once it is through, there is nothing to type to.
  const typing = running && step !== "checking" && step !== "finishing";
  const cancel = () => {
    if (running && step !== "checking") {
      void api.loginCancel(agent).catch((err) => setError(String(err)));
      return;
    }
    // Not running yet: nothing to show for it, so the window goes at once.
    givenUp.current = true;
    if (!starting) void api.loginCancel(agent).catch(() => {});
    onClose();
  };
  const waiting = running || state === "none";
  const url = running && step !== "finishing" ? loginUrl(text) : null;
  const status =
    state === "done"
      ? t(already ? "login.already" : "login.done")
      : state === "failed"
        ? t("login.failed")
        : state === "cancelled"
          ? t("login.cancelled")
          : t("login.running");

  // On the body: drawn inside the chat's line it took that line's centered, small text.
  // What is typed or pasted here is not the chat's, though React bubbles it there.
  return createPortal(
    <div onKeyDown={stop} onClick={stop} onPointerDown={stop} onPaste={stop}>
      <Modal open title={t("login.title")} onClose={onClose} className="login-dialog">
        <p className={"login-hint is-" + state} role="status">
          {state === "done" ? <Check size={16} /> : state === "failed" ? <CircleX size={16} /> : null}
          <span>{status}</span>
        </p>
        {text ? (
          <pre
            ref={box}
            className="login-screen"
            aria-live="polite"
            onScroll={(e) => {
              const el = e.currentTarget;
              atEnd.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
            }}
          >
            {screenParts(text).map((part, i) =>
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
        ) : (
          <div className="login-screen is-empty">
            {waiting ? <LoaderCircle className="spin" size={16} /> : null}
            <span>{t(waiting ? "login.loading" : state === "done" ? "login.resend" : "login.noScreen")}</span>
          </div>
        )}
        {error ? <p className="login-error">{error}</p> : null}
        <form
          className="field-block login-type"
          onSubmit={(e) => {
            e.preventDefault();
            send(typed + "\r");
            setTyped("");
          }}
        >
          <label className="field" htmlFor={inputId}>
            {t("login.type")}
          </label>
          <div className="login-row">
            <input
              id={inputId}
              className="textin"
              type="text"
              value={typed}
              disabled={!typing}
              autoComplete="off"
              spellCheck={false}
              placeholder={t("login.typeHint")}
              onChange={(e) => setTyped(e.target.value)}
            />
            <button type="submit" className="ghost" disabled={!typing}>
              {t("login.send")}
            </button>
          </div>
          <div className="login-keys">
            {KEYS.map(([label, data]) => (
              <button key={label} type="button" className="ghost sm" disabled={!typing} onClick={() => send(data)}>
                {label}
              </button>
            ))}
          </div>
          <p className="field-hint">{t("login.typeNote")}</p>
        </form>
        <div className="actions spread">
          {waiting ? (
            <button type="button" className="ghost" onClick={cancel}>
              {t("login.cancel")}
            </button>
          ) : (
            <button type="button" className="ghost" onClick={onClose}>
              {t("common.close")}
            </button>
          )}
          {url ? (
            <button type="button" className="primary login-open" onClick={() => void api.openUrl(url)}>
              <ExternalLink size={16} />
              {t("login.open")}
            </button>
          ) : state === "failed" || state === "cancelled" ? (
            <button type="button" className="primary" onClick={() => void begin()}>
              {t("login.retry")}
            </button>
          ) : null}
        </div>
      </Modal>
    </div>,
    document.body,
  );
}
