import { createContext, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Bookmark } from "../icons";
import { useT } from "../LocaleContext";
import { decodePathPercents } from "../markdown";
import type { AgentInfo, BookmarkPart } from "../types";

/** What the user's own press just did to a message, for as long as it moves. */
type Move = { on: boolean; late: boolean };
type Value = {
  marked: ReadonlySet<string>;
  /** The bookmarked pictures, by message and path. */
  pictured: ReadonlySet<string>;
  moves: ReadonlyMap<string, Move>;
  /** A press on the message's words, or on the pictures `paths`, which move as `key`. */
  set: (key: string, id: string, on: boolean, late: boolean, paths?: string[]) => void;
};

/** Longer than the longest of the bookmark animations in styles.css. */
export const BOOKMARK_MOVE_MS = 600;

const BookmarkContext = createContext<Value | null>(null);

const movingClass = (move: Move | undefined, on: boolean) =>
  !move || move.on !== on ? "" : on ? (move.late ? " bookmark-in is-late" : " bookmark-in") : " bookmark-out";

const pictureKey = (id: string, path: string) => id + "\n" + decodePathPercents(path);

/** One chat's bookmarked messages. Without `onSet` its balloons take none. */
export function BookmarkProvider({
  ids,
  parts,
  onSet,
  children,
}: {
  ids?: string[];
  parts?: AgentInfo["bookmarked_parts"];
  onSet?: (id: string, on: boolean, part?: BookmarkPart) => void;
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
  const press = useRef((key: string, id: string, on: boolean, late: boolean, paths?: string[]) => {
    window.clearTimeout(timers.get(key));
    setMoves((was) => new Map(was).set(key, { on, late }));
    timers.set(
      key,
      window.setTimeout(() => {
        timers.delete(key);
        setMoves((was) => {
          const next = new Map(was);
          next.delete(key);
          return next;
        });
      }, BOOKMARK_MOVE_MS),
    );
    if (!paths) latest.current?.(id, on);
    else paths.forEach((path) => latest.current?.(id, on, { kind: "image", path }));
  }).current;
  const key = (ids ?? []).join("\n");
  const pictures = JSON.stringify(
    (parts ?? []).flatMap((m) => (m.part.kind === "image" ? [pictureKey(m.id, m.part.path)] : [])),
  );
  const value = useMemo<Value | null>(
    () =>
      can
        ? { marked: new Set(key ? key.split("\n") : []), pictured: new Set(JSON.parse(pictures)), moves, set: press }
        : null,
    [can, key, pictures, moves, press],
  );
  return <BookmarkContext.Provider value={value}>{children}</BookmarkContext.Provider>;
}

/**
 * One message's bookmark, for anything that draws it: `on`, `set`, and the
 * class that moves its icon after the user's own press (styles.css,
 * `.bookmark-in` and `.bookmark-out`). A refused save flips `on` back, and
 * the class only goes with the way that was pressed, so nothing moves again.
 * With `pictures` it is that group's: `on` when all of them are. Null where bookmarks are not taken.
 */
export function useBookmark(id: string, pictures?: string[]) {
  const bookmarks = useContext(BookmarkContext);
  if (!bookmarks) return null;
  const has = (path: string) => bookmarks.pictured.has(pictureKey(id, path));
  const on = !pictures ? bookmarks.marked.has(id) : pictures.every(has);
  const key = pictures ? id + "\n" + pictures.join("\n") : id;
  const move = bookmarks.moves.get(key);
  const moving = movingClass(move, on);
  return {
    on,
    moving,
    has,
    /** One of the group's pictures is moving from a press of its own. */
    oneMoving: !!pictures?.some((path) => bookmarks.moves.has(id + "\n" + path)),
    /** `only` presses one picture of the group. */
    set: (to: boolean, late = false, only?: string) =>
      bookmarks.set(only ? id + "\n" + only : key, id, to, late, only ? [only] : pictures?.filter((path) => has(path) !== to)),
  };
}

/**
 * Bookmark or unbookmark, in a balloon's buttons. Shown under a tapped balloon
 * on a touch screen; a swipe and the right click menu press it everywhere.
 */
export function BookmarkButton({ id, pictures }: { id: string; pictures?: string[] }) {
  const t = useT();
  const bookmark = useBookmark(id, pictures);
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
export function BookmarkMark({ id, pictures }: { id: string; pictures?: string[] }) {
  const bookmark = useBookmark(id, pictures);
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
  const keys = written.map((path) => pictureKey(row.id, path));
  const on = keys.some((key) => bookmarks.pictured.has(key));
  const move = written.map((path) => bookmarks.moves.get(row.id + "\n" + path)).find(Boolean);
  const moving = movingClass(move, on);
  return on || moving ? <Mark on={on} moving={moving} /> : null;
}

/** A picture that stands alone in a row, as a box its mark can sit on. */
export function ShotCell({ written, children }: { written: string; children: ReactNode }) {
  if (!useContext(ShotMarks)) return <>{children}</>;
  return (
    <span className="md-lone">
      {children}
      <ShotMark written={[written]} />
    </span>
  );
}
