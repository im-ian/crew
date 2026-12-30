import { createContext, useContext, useMemo, useRef, type ReactNode } from "react";
import { Bookmark, BookmarkX } from "../icons";
import { isMarked } from "../bookmarkHold";
import { useT } from "../LocaleContext";
import type { AgentInfo, BookmarkPart } from "../types";

type Value = {
  bot: AgentInfo;
  set: (id: string, on: boolean, part?: BookmarkPart) => void;
};

const BookmarkContext = createContext<Value | null>(null);

const CARD: BookmarkPart = { kind: "card" };

/** One chat's bookmarks. Without `onSet` its balloons and cards take none. */
export function BookmarkProvider({
  agent,
  onSet,
  children,
}: {
  agent?: AgentInfo | null;
  onSet?: Value["set"];
  children: ReactNode;
}) {
  const latest = useRef(onSet);
  latest.current = onSet;
  const can = !!onSet;
  // The list polls: the same marks must not redraw every line.
  const key = JSON.stringify([agent?.bookmarks ?? [], agent?.bookmarked_parts ?? []]);
  const value = useMemo<Value | null>(
    () =>
      can && agent
        ? { bot: agent, set: (id, on, part) => latest.current?.(id, on, part) }
        : null,
    [can, agent?.id, key],
  );
  return <BookmarkContext.Provider value={value}>{children}</BookmarkContext.Provider>;
}

/** Whether message `id`, or that part of it, is marked, and the press that changes it. Null where nothing is bookmarked. */
function useMark(id: string, part?: BookmarkPart): { on: boolean; toggle: () => void } | null {
  const bookmarks = useContext(BookmarkContext);
  if (!bookmarks) return null;
  const on = isMarked(bookmarks.bot, id, part);
  return { on, toggle: () => bookmarks.set(id, !on, part) };
}

/**
 * Bookmark or unbookmark, in a balloon's buttons. Shown under a tapped balloon
 * on a touch screen; a swipe and the right click menu press it everywhere.
 */
export function BookmarkButton({ id, part }: { id: string; part?: BookmarkPart }) {
  const t = useT();
  const mark = useMark(id, part);
  if (!mark) return null;
  const { on, toggle } = mark;
  const label = t(on ? "bookmark.remove" : "bookmark.add");
  return (
    <button
      type="button"
      className="copy-btn bookmark-btn"
      data-on={on || undefined}
      title={label}
      aria-label={label}
      onClick={(e) => {
        e.stopPropagation();
        toggle();
      }}
    >
      {on ? <BookmarkX size={13} /> : <Bookmark size={13} />}
    </button>
  );
}

/** The small mark on a bookmarked message's balloon or card. */
export function BookmarkMark({ id, part }: { id: string; part?: BookmarkPart }) {
  const mark = useMark(id, part);
  return mark?.on ? <Mark /> : null;
}

/** The mark on a picture group, when one of its pictures is bookmarked. `words` is what the group is written as. */
export function PictureMark({ id, words }: { id: string; words: string }) {
  const bookmarks = useContext(BookmarkContext);
  const marked = bookmarks?.bot.bookmarked_parts?.some(
    // Kept as the message writes it.
    (m) => m.id === id && m.part.kind === "image" && words.includes(m.part.path),
  );
  return marked ? <Mark /> : null;
}

function Mark() {
  const t = useT();
  return (
    <span className="bookmark-mark" role="img" aria-label={t("bookmark.title")}>
      <Bookmark size={16} />
    </span>
  );
}

type CardValue = { on: boolean; toggle: () => void };

const CardContext = createContext<CardValue | null>(null);

/** The bookmark of the card being drawn, for its own menu. */
export const useCardBookmark = () => useContext(CardContext);

/**
 * A message's cards, with their mark and, under a tapped card on a touch
 * screen, their bookmark button. The right click menu presses that button too.
 * Nothing of the card goes into the bookmark: it names the message.
 */
export function CardRow({ id, children }: { id: string; children: ReactNode }) {
  const mark = useMark(id, CARD);
  return (
    <div className="card-row">
      <CardContext.Provider value={mark}>{children}</CardContext.Provider>
      <BookmarkMark id={id} part={CARD} />
      {mark ? (
        <div className="msg-actions">
          <BookmarkButton id={id} part={CARD} />
        </div>
      ) : null}
    </div>
  );
}
