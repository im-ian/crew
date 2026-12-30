import { createContext, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Bookmark } from "../icons";
import { isMarked, markKey } from "../bookmarkHold";
import { useT } from "../LocaleContext";
import type { AgentInfo, BookmarkPart } from "../types";

/** What the user's own press just did to a message or a part of it, for as long as it moves. */
type Move = { on: boolean; late: boolean };
type Value = {
  bot: AgentInfo;
  /** By `markKey`: the words, a card and a picture of one message move on their own. */
  moves: ReadonlyMap<string, Move>;
  /** A press. `late`: the balloon is still swinging back from a swipe. */
  set: (id: string, on: boolean, late?: boolean, part?: BookmarkPart) => void;
};

/** Longer than the longest of the bookmark animations in styles.css. */
export const BOOKMARK_MOVE_MS = 600;

const BookmarkContext = createContext<Value | null>(null);

const CARD: BookmarkPart = { kind: "card" };

/** One chat's bookmarks. Without `onSet` its balloons and cards take none. */
export function BookmarkProvider({
  agent,
  onSet,
  children,
}: {
  agent?: AgentInfo | null;
  onSet?: (id: string, on: boolean, part?: BookmarkPart) => void;
  children: ReactNode;
}) {
  const latest = useRef(onSet);
  latest.current = onSet;
  const can = !!onSet;
  // Only a press writes here. A list from the daemon, another device's change
  // or a chat being opened changes `bot` alone, so none of them move.
  const [moves, setMoves] = useState<ReadonlyMap<string, Move>>(() => new Map());
  const timers = useRef(new Map<string, number>()).current;
  useEffect(() => () => timers.forEach((timer) => window.clearTimeout(timer)), [timers]);
  const press = useRef((id: string, on: boolean, late = false, part?: BookmarkPart) => {
    const at = markKey(id, part);
    window.clearTimeout(timers.get(at));
    setMoves((was) => new Map(was).set(at, { on, late }));
    timers.set(
      at,
      window.setTimeout(() => {
        timers.delete(at);
        setMoves((was) => {
          const next = new Map(was);
          next.delete(at);
          return next;
        });
      }, BOOKMARK_MOVE_MS),
    );
    latest.current?.(id, on, part);
  }).current;
  // The list polls: the same marks must not redraw every line.
  const key = JSON.stringify([agent?.bookmarks ?? [], agent?.bookmarked_parts ?? []]);
  const value = useMemo<Value | null>(
    () => (can && agent ? { bot: agent, moves, set: press } : null),
    [can, agent?.id, key, moves, press],
  );
  return <BookmarkContext.Provider value={value}>{children}</BookmarkContext.Provider>;
}

/**
 * The bookmark of message `id`, or of one part of it, for anything that draws
 * it: `on`, `set`, and the class that moves its icon after the user's own press
 * (styles.css, `.bookmark-in` and `.bookmark-out`). A refused save flips `on`
 * back, and the class only goes with the way that was pressed, so nothing moves
 * again. Null where bookmarks are not taken.
 */
export function useBookmark(id: string, part?: BookmarkPart) {
  const bookmarks = useContext(BookmarkContext);
  if (!bookmarks) return null;
  const on = isMarked(bookmarks.bot, id, part);
  const move = bookmarks.moves.get(markKey(id, part));
  const moving = !move || move.on !== on ? "" : on ? (move.late ? " bookmark-in is-late" : " bookmark-in") : " bookmark-out";
  return { on, moving, set: (to: boolean, late?: boolean) => bookmarks.set(id, to, late, part) };
}

/**
 * Bookmark or unbookmark, in a balloon's buttons. Shown under a tapped balloon
 * on a touch screen; a swipe and the right click menu press it everywhere.
 */
export function BookmarkButton({ id, part }: { id: string; part?: BookmarkPart }) {
  const t = useT();
  const bookmark = useBookmark(id, part);
  if (!bookmark) return null;
  const { on, moving } = bookmark;
  const label = t(on ? "bookmark.remove" : "bookmark.add");
  return (
    <button
      type="button"
      className={"copy-btn bookmark-btn" + moving}
      data-on={on || undefined}
      title={label}
      aria-label={label}
      onClick={(e) => {
        e.stopPropagation();
        // A swipe presses this button as it lets the balloon go (swipeReply.ts).
        const swiped = e.currentTarget.dataset.swiped !== undefined;
        delete e.currentTarget.dataset.swiped;
        bookmark.set(!on, swiped);
      }}
    >
      <Bookmark size={13} />
    </button>
  );
}

/**
 * The small mark on a bookmarked message's balloon or card, or on any box that
 * is `position: relative`. After the user takes it off it stays to fade out.
 */
export function BookmarkMark({ id, part }: { id: string; part?: BookmarkPart }) {
  const t = useT();
  const bookmark = useBookmark(id, part);
  if (!bookmark || (!bookmark.on && !bookmark.moving)) return null;
  const { on, moving } = bookmark;
  return (
    <span
      className={"bookmark-mark" + moving}
      role="img"
      aria-label={on ? t("bookmark.title") : undefined}
      aria-hidden={on ? undefined : true}
    >
      <Bookmark size={16} />
    </span>
  );
}

/** The mark on a picture group, when one of its pictures is bookmarked. `words` is what the group is written as. */
export function PictureMark({ id, words }: { id: string; words: string }) {
  const t = useT();
  const bookmarks = useContext(BookmarkContext);
  const marked = bookmarks?.bot.bookmarked_parts?.some(
    // Kept as the message writes it.
    (m) => m.id === id && m.part.kind === "image" && words.includes(m.part.path),
  );
  return marked ? (
    <span className="bookmark-mark" role="img" aria-label={t("bookmark.title")}>
      <Bookmark size={16} />
    </span>
  ) : null;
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
export function CardRow({ id, time, children }: { id: string; time?: ReactNode; children: ReactNode }) {
  const bookmark = useBookmark(id, CARD);
  const card = bookmark ? { on: bookmark.on, toggle: () => bookmark.set(!bookmark.on) } : null;
  return (
    <div className="card-row">
      <CardContext.Provider value={card}>{children}</CardContext.Provider>
      <BookmarkMark id={id} part={CARD} />
      {card ? (
        <div className="msg-actions">
          {time}
          <BookmarkButton id={id} part={CARD} />
        </div>
      ) : null}
    </div>
  );
}
