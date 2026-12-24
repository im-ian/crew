import { useT } from "../LocaleContext";
import { sentTarget } from "../peek";
import { oneLine, plainText } from "../reply";
import type { AgentInfo } from "../types";
import { Avatar } from "./Avatar";

/** The bot a quoted message came from or went to. The user's own has none. */
export function quoteFrom(from: string): string | null {
  if (from === "user") return null;
  return sentTarget(from) ?? from;
}

/** Which of a row's quotes say whose they are: the first of each run from the same bot. */
export function namedQuotes(froms: string[]): boolean[] {
  return froms.map((from, i) => i === 0 || quoteFrom(from) !== quoteFrom(froms[i - 1]));
}

/** How much of the quoted words the tooltip and a screen reader get. */
const TITLE = 200;

/**
 * The message a reply answers, on one line: the face of the bot it was with,
 * its name, and the first of its words. A sent reply's balloon and a reply
 * being written draw the same thing. Whose it is stays in the tooltip and the
 * spoken name when the row has no room for the name.
 */
export function ReplyQuote({
  agent,
  who,
  snippet,
  onClick,
  named = true,
  raw = false,
}: {
  agent: AgentInfo | null;
  who: string;
  snippet: string;
  onClick?: () => void;
  /** False after another quote from the same bot: its face is enough. */
  named?: boolean;
  /** Dragged words, shown as selected. A whole message is the plain reading. */
  raw?: boolean;
}) {
  const t = useT();
  const text = raw ? snippet : plainText(snippet);
  const about = `${t("thread.replyTo", { who })}: ${oneLine(text, TITLE)}`;
  return (
    <button
      type="button"
      className="reply-quote"
      title={about}
      aria-label={`${about} (${t("thread.jumpToReply")})`}
      onClick={onClick}
    >
      {agent ? (
        <Avatar
          as="span"
          noTrack
          className="reply-quote-face"
          id={agent.id}
          name={who}
          src={agent.avatar}
          shape={agent.avatar_shape}
          color={agent.avatar_color}
        />
      ) : null}
      {/* With no face to go by, the name always stays. */}
      {named || !agent ? <b className={"reply-quote-who" + (agent ? "" : " is-kept")}>{who}</b> : null}
      <span className="reply-quote-text">{text}</span>
    </button>
  );
}
