import { createContext, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Bookmark } from "../icons";
import { useT } from "../LocaleContext";

/** What the user's own press just did to a message, for as long as it moves. */
type Move = { on: boolean; late: boolean };
type Value = {
  marked: ReadonlySet<string>;
  moves: ReadonlyMap<string, Move>;
  /** A press. `late`: the balloon is still swinging back from a swipe. */
  set: (id: string, on: boolean, late?: boolean) => void;
};

/** Longer than the longest of the bookmark animations in styles.css. */
export const BOOKMARK_MOVE_MS = 600;

const BookmarkContext = createContext<Value | null>(null);

/** One chat's bookmarked messages. Without `onSet` its balloons take none. */
export function BookmarkProvider({
  ids,
  onSet,
  children,
}: {
  ids?: string[];
  onSet?: (id: string, on: boolean) => void;
  children: ReactNode;
}) {
  const latest = useRef(onSet);
  latest.current = onSet;
  const can = !!onSet;
  // Only a press writes here. A list from the daemon, another device's change
  // or a chat being opened changes `ids` alone, so none of them move.
  const [moves, setMoves] = useState<ReadonlyMap<string, Move>>(() => new Map());
  const timers = useRef(new Map<string, number>()).current;
  useEffect(() => () => timers.forEach((timer) => window.clearTimeout(timer)), [timers]);
  const press = useRef((id: string, on: boolean, late = false) => {
    window.clearTimeout(timers.get(id));
    setMoves((was) => new Map(was).set(id, { on, late }));
    timers.set(
      id,
      window.setTimeout(() => {
        timers.delete(id);
        setMoves((was) => {
          const next = new Map(was);
          next.delete(id);
          return next;
        });
      }, BOOKMARK_MOVE_MS),
    );
    latest.current?.(id, on);
  }).current;
  const key = (ids ?? []).join("\n");
  const value = useMemo<Value | null>(
    () => (can ? { marked: new Set(key ? key.split("\n") : []), moves, set: press } : null),
    [can, key, moves, press],
  );
  return <BookmarkContext.Provider value={value}>{children}</BookmarkContext.Provider>;
}

/**
 * One message's bookmark, for anything that draws it: `on`, `set`, and the
 * class that moves its icon after the user's own press (styles.css,
 * `.bookmark-in` and `.bookmark-out`). A refused save flips `on` back, and
 * the class only goes with the way that was pressed, so nothing moves again.
 * Null where bookmarks are not taken.
 */
export function useBookmark(id: string) {
  const bookmarks = useContext(BookmarkContext);
  if (!bookmarks) return null;
  const on = bookmarks.marked.has(id);
  const move = bookmarks.moves.get(id);
  const moving = !move || move.on !== on ? "" : on ? (move.late ? " bookmark-in is-late" : " bookmark-in") : " bookmark-out";
  return { on, moving, set: (to: boolean, late?: boolean) => bookmarks.set(id, to, late) };
}

/**
 * Bookmark or unbookmark, in a balloon's buttons. Shown under a tapped balloon
 * on a touch screen; a swipe and the right click menu press it everywhere.
 */
export function BookmarkButton({ id }: { id: string }) {
  const t = useT();
  const bookmark = useBookmark(id);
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
 * The small mark on a bookmarked message's balloon, or on any box that is
 * `position: relative`. After the user takes it off it stays to fade out.
 */
export function BookmarkMark({ id }: { id: string }) {
  const t = useT();
  const bookmark = useBookmark(id);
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
