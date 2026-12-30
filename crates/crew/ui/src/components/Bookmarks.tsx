import { createContext, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Bookmark } from "../icons";
import { isMarked, markKey } from "../bookmarkHold";
import { useT } from "../LocaleContext";
import type { AgentInfo, BookmarkPart } from "../types";

/** What the user's own press just did to a message or a part of it, for as long as it moves. */
type Move = { on: boolean; late: boolean };
type Value = {
  bot: AgentInfo;
  /** By `markKey`, or `groupKey` for a picture group: each moves on its own. */
  moves: ReadonlyMap<string, Move>;
  /** A press. `late`: the balloon is still swinging back from a swipe. */
  set: (id: string, on: boolean, late?: boolean, part?: BookmarkPart) => void;
  /** A press on a picture group: all of `paths` move as one. */
  setAll: (id: string, on: boolean, late: boolean, paths: string[], change: string[]) => void;
};

/** Longer than the longest of the bookmark animations in styles.css. */
export const BOOKMARK_MOVE_MS = 600;

const BookmarkContext = createContext<Value | null>(null);

const movingClass = (move: Move | undefined, on: boolean) =>
  !move || move.on !== on ? "" : on ? (move.late ? " bookmark-in is-late" : " bookmark-in") : " bookmark-out";

const picture = (path: string): BookmarkPart => ({ kind: "image", path });
const groupKey = (id: string, paths: string[]) => JSON.stringify([id, ...paths]);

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
  const start = useRef((at: string, on: boolean, late: boolean) => {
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
  }).current;
  const press = useRef((id: string, on: boolean, late = false, part?: BookmarkPart) => {
    start(markKey(id, part), on, late);
    latest.current?.(id, on, part);
  }).current;
  const pressAll = useRef((id: string, on: boolean, late: boolean, paths: string[], change: string[]) => {
    start(groupKey(id, paths), on, late);
    change.forEach((path) => latest.current?.(id, on, picture(path)));
  }).current;
  // The list polls: the same marks must not redraw every line.
  const key = JSON.stringify([agent?.bookmarks ?? [], agent?.bookmarked_parts ?? []]);
  const value = useMemo<Value | null>(
    () => (can && agent ? { bot: agent, moves, set: press, setAll: pressAll } : null),
    [can, agent?.id, key, moves, press, pressAll],
  );
  return <BookmarkContext.Provider value={value}>{children}</BookmarkContext.Provider>;
}

/**
 * The bookmark of message `id`, or of one part of it, for anything that draws
 * it: `on`, `set`, and the class that moves its icon after the user's own press
 * (styles.css, `.bookmark-in` and `.bookmark-out`). A refused save flips `on`
 * back, and the class only goes with the way that was pressed, so nothing moves
 * again. With a list of pictures it is that group's: `on` when all of them are.
 * Null where bookmarks are not taken.
 */
export function useBookmark(id: string, of?: BookmarkPart | string[]) {
  const bookmarks = useContext(BookmarkContext);
  if (!bookmarks) return null;
  const pictures = Array.isArray(of) ? of : undefined;
  const part = Array.isArray(of) ? undefined : of;
  const has = (path: string) => isMarked(bookmarks.bot, id, picture(path));
  const on = pictures ? pictures.every(has) : isMarked(bookmarks.bot, id, part);
  const moving = movingClass(bookmarks.moves.get(pictures ? groupKey(id, pictures) : markKey(id, part)), on);
  return {
    on,
    moving,
    has,
    /** One of the group's pictures is moving from a press of its own. */
    oneMoving: !!pictures?.some((path) => bookmarks.moves.has(markKey(id, picture(path)))),
    /** `only` presses one picture of the group. */
    set: (to: boolean, late = false, only?: string) => {
      if (only) bookmarks.set(id, to, late, picture(only));
      else if (pictures) bookmarks.setAll(id, to, late, pictures, pictures.filter((path) => has(path) !== to));
      else bookmarks.set(id, to, late, part);
    },
  };
}

/**
 * Bookmark or unbookmark, in a balloon's buttons. Shown under a tapped balloon
 * on a touch screen; a swipe and the right click menu press it everywhere.
 */
export function BookmarkButton({ id, part, pictures }: { id: string; part?: BookmarkPart; pictures?: string[] }) {
  const t = useT();
  const bookmark = useBookmark(id, pictures ?? part);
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
export function BookmarkMark({ id, part, pictures }: { id: string; part?: BookmarkPart; pictures?: string[] }) {
  const bookmark = useBookmark(id, pictures ?? part);
  if (!bookmark || (!bookmark.on && !bookmark.moving)) return null;
  return <Mark {...bookmark} />;
}

function Mark({ on, moving }: { on: boolean; moving: string }) {
  const t = useT();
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

/** A picture row's cells: they wear their own marks while `each`. */
export const ShotMarks = createContext<{ id: string; each: boolean } | null>(null);

/** The mark on one cell of a picture row. `written` is what the cell stands for: a "+N" cell, all it folds. */
export function ShotMark({ written }: { written: string[] }) {
  const row = useContext(ShotMarks);
  const bookmarks = useContext(BookmarkContext);
  if (!row?.each || !bookmarks) return null;
  const on = written.some((path) => isMarked(bookmarks.bot, row.id, picture(path)));
  const move = written.map((path) => bookmarks.moves.get(markKey(row.id, picture(path)))).find(Boolean);
  const moving = movingClass(move, on);
  return on || moving ? <Mark on={on} moving={moving} /> : null;
}

/** A picture that stands alone in a row, as a box its mark can sit on. */
export function ShotCell({ written, children }: { written: string; children: ReactNode }) {
  if (!useContext(ShotMarks)) return <>{children}</>;
  return (
    <span className="md-lone" data-shot={JSON.stringify([written])}>
      {children}
      <ShotMark written={[written]} />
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
