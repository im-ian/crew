import { useLayoutEffect, useRef, useState } from "react";
import type { TFn } from "../i18n";
import { useT } from "../LocaleContext";
import { groupPictureReplies, pictureQuote, type ReplyHead } from "../reply";
import type { AgentInfo } from "../types";
import { useFitNames } from "../useFitNames";
import { usePopover } from "../usePopover";
import { PictureQuote } from "./PictureQuote";
import { namedQuotes, quoteFrom, ReplyQuote } from "./ReplyQuote";

/** Quotes a balloon shows before "+N": this many, and one fewer in a narrow chat. */
export const QUOTES_WIDE = 3;
export const QUOTES_NARROW = 2;
const LIST_WIDTH = 440;
const EDGE = 12;

/**
 * The quotes a sent message opens with, on one line in the order picked. Past
 * what the line shows, "+N" opens all of them as a list. `alone` draws them on
 * their own where there is no balloon to open, above a picture or in a note
 * between bots.
 */
export function ReplyQuotes({
  replies: sent,
  agents,
  whoOf,
  onJump,
  alone = false,
  marksAgent,
}: {
  replies: ReplyHead[];
  agents: AgentInfo[];
  whoOf: (from: string, agents: AgentInfo[], t: TFn) => string;
  onJump?: (id: string) => void;
  alone?: boolean;
  /** This chat, so a picture quote reopens with the areas sent about it. */
  marksAgent?: string | null;
}) {
  const t = useT();
  const replies = groupPictureReplies(sent);
  const row = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const { open, setOpen, rootRef } = usePopover(replies.length > QUOTES_NARROW);
  // A picture opened from the list keeps its preview after the list is put away.
  const [held, setHeld] = useState(false);
  const named = namedQuotes(replies.map((r) => r.from));
  useFitNames(row, JSON.stringify(replies.map((r) => [r.from, r.snippet])));

  // Above the quotes, or under them when the chat has no room above; never
  // past the sides of the chat, which cuts what hangs out.
  useLayoutEffect(() => {
    const root = rootRef.current;
    const el = list.current;
    if (!open || !root || !el) return;
    const chat = root.closest(".thread")?.getBoundingClientRect() ?? document.documentElement.getBoundingClientRect();
    const at = root.getBoundingClientRect();
    const width = Math.min(LIST_WIDTH, chat.width - 2 * EDGE);
    el.style.width = `${width}px`;
    const mine = at.left + at.width / 2 > chat.left + chat.width / 2;
    const left = Math.max(chat.left + EDGE, Math.min(mine ? at.right - width : at.left, chat.right - EDGE - width));
    el.style.left = `${left - at.left}px`;
    const above = at.top - chat.top;
    el.classList.toggle("is-under", above < el.offsetHeight + EDGE && above < chat.bottom - at.bottom);
  }, [open]);

  if (!replies.length) return null;

  const draw = (reply: ReplyHead, i: number, inList: boolean) => {
    const picture = pictureQuote(reply);
    if (picture) {
      return (
        <PictureQuote
          key={i}
          quote={picture}
          refs={reply.refs}
          agent={marksAgent}
          onPreview={
            inList
              ? (on) => {
                  setHeld(on);
                  if (on) setOpen(false);
                }
              : undefined
          }
        />
      );
    }
    const id = quoteFrom(reply.from);
    return (
      <ReplyQuote
        key={i}
        agent={id ? agents.find((a) => a.id === id) ?? null : null}
        who={whoOf(reply.from, agents, t)}
        snippet={reply.snippet}
        raw={reply.partial}
        named={inList || named[i]}
        onClick={() => {
          setOpen(false);
          onJump?.(reply.id);
        }}
      />
    );
  };

  return (
    <div ref={rootRef} className={"reply-quotes" + (alone ? " is-alone" : "") + (replies.length === 1 ? " is-one" : "")}>
      <div ref={row} className="reply-quotes-row">
        {replies.slice(0, QUOTES_WIDE).map((reply, i) => draw(reply, i, false))}
        {replies.length > QUOTES_NARROW ? (
          <button
            type="button"
            className={"reply-quotes-more" + (replies.length > QUOTES_WIDE ? "" : " is-narrow-only")}
            title={t("thread.quotesAll", { n: replies.length })}
            aria-label={t("thread.quotesAll", { n: replies.length })}
            aria-expanded={open}
            onClick={() => setOpen(!open)}
          >
            {/* How many are left depends on the chat's width, so the style picks one. */}
            <span className="is-wide">+{replies.length - QUOTES_WIDE}</span>
            <span className="is-narrow">+{replies.length - QUOTES_NARROW}</span>
          </button>
        ) : null}
      </div>
      {open || held ? (
        <div ref={list} className="reply-quotes-list" role="group" aria-label={t("thread.quotesList")} hidden={!open}>
          {replies.map((reply, i) => draw(reply, i, true))}
        </div>
      ) : null}
    </div>
  );
}
