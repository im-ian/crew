import { createContext, useContext, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { api } from "../api";
import { messageClockParts } from "../clock";
import type { Forward } from "../forward";
import { ChevronRight, MessageSquareShare } from "../icons";
import { useLocale, useT } from "../LocaleContext";
import type { AgentInfo } from "../types";
import { Avatar } from "./Avatar";
import { MdBody } from "./MdBody";

type Sent = Awaited<ReturnType<typeof api.forwards>>[number];

type Value = {
  agents: readonly AgentInfo[];
  /** What was forwarded out of this chat and has gone. */
  sent: readonly Sent[];
  openOrigin: (chat: string, id: string) => void;
  openSent: (to: string, row: string) => void;
};

const TrailContext = createContext<Value | null>(null);

/** Where the chat's forwards came from and went. Without it a card does not open anything. */
export function ForwardTrail({
  chat,
  agents,
  onOpenOrigin,
  onOpenSent,
  children,
}: {
  chat: string | null;
  agents: readonly AgentInfo[];
  onOpenOrigin: (chat: string, id: string) => void;
  onOpenSent: (to: string, row: string) => void;
  children: ReactNode;
}) {
  const [read, setRead] = useState<{ chat: string; items: Sent[] } | null>(null);
  // A line waiting at another bot goes out without anything changing here, so
  // the list is read again when a bot starts or ends a turn.
  const turns = agents.map((a) => `${a.id}:${a.status}`).join();
  useEffect(() => {
    if (!chat) return;
    let live = true;
    api.forwards(chat).then(
      (items) => live && setRead({ chat, items: Array.isArray(items) ? items : [] }),
      // A daemon from before forwarding has no list.
      () => {},
    );
    return () => {
      live = false;
    };
  }, [chat, turns]);
  return (
    <TrailContext.Provider
      value={{
        agents,
        sent: read && read.chat === chat ? read.items : [],
        openOrigin: onOpenOrigin,
        openSent: onOpenSent,
      }}
    >
      {children}
    </TrailContext.Provider>
  );
}

/** Under a forwarded message: each bot that got it, and a way to that line. */
export function ForwardedTo({ id }: { id: string }) {
  const t = useT();
  const trail = useContext(TrailContext);
  if (!trail) return null;
  // Oldest first, so the newest line of each bot is the one kept.
  const last = new Map(trail.sent.filter((s) => s.id === id).map((s) => [s.to, s.row]));
  return (
    <>
      {[...last].map(([to, row]) => (
        <button key={to} type="button" className="forwarded-to" onClick={() => trail.openSent(to, row)}>
          <MessageSquareShare size={12} />
          {t("forward.sentTo", { name: trail.agents.find((a) => a.id === to)?.name || to })}
        </button>
      ))}
    </>
  );
}

const MEDIA_LINE = /^\s*(?:!\[[^\]]*\]\(.+\)|\[[^\]]*\]\(.+\s"(?:video|audio)"\))\s*$/;
/** A link to a file, not to a web page: how an attachment is written. */
const FILE_LINE = /^\s*\[[^\]]*\]\((?!<?(?:https?|mailto):).+\)\s*$/;

/** A file on this PC, not a web address. */
const LOCAL_TARGET = /\]\((?!<?https?:)/;

/** The message's words, and the pictures and files to draw under them. */
function splitAttached(text: string): { words: string; attached: string } {
  const words: string[] = [];
  const attached: string[] = [];
  const lines = text.split("\n");
  // Files are attached at the end; one in the middle of the words is part of them.
  let end = lines.length;
  while (end > 0 && (!lines[end - 1].trim() || MEDIA_LINE.test(lines[end - 1]) || FILE_LINE.test(lines[end - 1]))) end -= 1;
  let fenced = false;
  lines.forEach((line, i) => {
    if (/^\s*(?:```|~~~)/.test(line)) fenced = !fenced;
    if (!fenced && line.trim() && (i >= end || MEDIA_LINE.test(line))) attached.push(line.trim());
    else words.push(line);
  });
  return { words: words.join("\n").trim(), attached: attached.join("\n\n") };
}

/** One forwarded message inside the user's balloon. */
export function ForwardCard({
  forward,
  baseDir,
  remote = false,
}: {
  forward: Forward;
  baseDir?: string;
  /** Sent to a bot on another PC, which gets the words but not this PC's files. */
  remote?: boolean;
}) {
  const t = useT();
  const { locale } = useLocale();
  const trail = useContext(TrailContext);
  const [open, setOpen] = useState(false);
  const [long, setLong] = useState(false);
  const body = useRef<HTMLDivElement>(null);
  const { words, attached } = splitAttached(forward.text);
  const agents = trail ? [...trail.agents] : [];
  const mine = forward.from === "user";
  const bot = mine ? undefined : agents.find((a) => a.id === forward.from);
  const { day, time } = messageClockParts(forward.ts, locale);

  useLayoutEffect(() => {
    const el = body.current;
    if (!el || open) return;
    const measure = () => setLong(el.scrollHeight > el.clientHeight + 1);
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(measure);
    watch.observe(el);
    return () => watch.disconnect();
  }, [words, open]);

  const head = (
    <>
      <MessageSquareShare size={13} />
      {bot ? (
        <Avatar
          as="span"
          noTrack
          id={bot.id}
          name={bot.name || bot.id}
          src={bot.avatar}
          shape={bot.avatar_shape}
          color={bot.avatar_color}
        />
      ) : null}
      <b>{mine ? t("forward.mine") : t("forward.from", { name: bot?.name || forward.from })}</b>
      <span>{[day, time].filter(Boolean).join(" ")}</span>
    </>
  );
  return (
    <div className="forward-card">
      {trail ? (
        <button type="button" className="forward-card-head" onClick={() => trail.openOrigin(forward.chat, forward.id)}>
          {head}
          <ChevronRight size={13} />
        </button>
      ) : (
        <div className="forward-card-head">{head}</div>
      )}
      {words ? (
        <div ref={body} className={"forward-card-words" + (open ? "" : long ? " is-fold is-cut" : " is-fold")}>
          <MdBody className="md" text={words} agents={agents} baseDir={baseDir} />
        </div>
      ) : null}
      {words && (long || open) ? (
        <button type="button" className="forward-card-more" aria-expanded={open} onClick={() => setOpen(!open)}>
          {t(open ? "forward.showLess" : "forward.showAll")}
        </button>
      ) : null}
      {attached ? <MdBody className="forward-card-attached md" text={attached} agents={agents} baseDir={baseDir} /> : null}
      {remote && LOCAL_TARGET.test(attached) ? <div className="forward-card-unsent">{t("forward.filesKept")}</div> : null}
    </div>
  );
}
