import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import { Check, Copy } from "../icons";
import { useT } from "../LocaleContext";
import { copyText } from "./CopyButton";

/**
 * The line's words and the commands between its backticks, in order. `tail` is
 * what is joined to a command with no space, such as a Korean particle: it
 * stays on the command's row.
 */
export function lineParts(text: string): { text: string; command: boolean; tail?: string }[] {
  return text
    .split(/(`[^`]+`\S*)/)
    .filter((part) => part !== "")
    .map((part) => {
      const found = /^`([^`]+)`(\S*)$/.exec(part);
      return found ? { text: found[1], command: true, tail: found[2] } : { text: part, command: false };
    });
}

/** A command to run in a terminal: a press copies it. */
function Command({ text }: { text: string }) {
  const t = useT();
  const [copied, setCopied] = useState(false);
  const timer = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(timer.current), []);
  const label = copied ? t("common.copied") : t("common.copy");
  return (
    <button
      type="button"
      className={"login-cmd" + (copied ? " is-done" : "")}
      title={label}
      aria-label={`${text}, ${label}`}
      onClick={async () => {
        if (!(await copyText(text))) return;
        setCopied(true);
        window.clearTimeout(timer.current);
        timer.current = window.setTimeout(() => setCopied(false), 1200);
      }}
    >
      <code>{text}</code>
      {copied ? <Check size={12} /> : <Copy size={12} />}
    </button>
  );
}

/**
 * Crew's line that a bot's CLI needs a login. The user signs in on their own
 * terminal; the button then has Crew look and send what waited.
 */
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
  const [look, setLook] = useState<"idle" | "checking" | "out" | "failed">("idle");
  const press = async () => {
    if (!agent || look === "checking") return;
    setLook("checking");
    try {
      // Signed in, the daemon folds this line itself.
      setLook((await api.loginRetry(agent)) ? "out" : "idle");
    } catch {
      // A daemon that is down, or too old to know the request.
      setLook("failed");
    }
  };
  const note =
    look === "checking"
      ? t("login.checking")
      : look === "out"
        ? t("login.stillOut")
        : look === "failed"
          ? t("login.checkFailed")
          : "";
  return (
    <div className={"sys-note login-line" + (done ? " is-done" : "") + (flash ? " flash" : "")} data-msg-id={id}>
      <span>
        {lineParts(text).map((part, i) =>
          part.command ? (
            <span key={i} className="login-cmd-run">
              <Command text={part.text} />
              {part.tail}
            </span>
          ) : (
            part.text
          ),
        )}
      </span>
      {!done && agent ? (
        <>
          <button
            type="button"
            className="primary sm login-line-go"
            disabled={look === "checking"}
            onClick={() => void press()}
          >
            {t("login.retry")}
          </button>
          <span className="login-line-note" role="status">
            {note}
          </span>
        </>
      ) : null}
    </div>
  );
}
