import { createContext, useContext, useMemo, useRef, type ReactNode } from "react";
import { Bookmark, BookmarkMinus } from "../icons";
import { useT } from "../LocaleContext";

type Value = { marked: ReadonlySet<string>; set: (id: string, on: boolean) => void };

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
  const key = (ids ?? []).join("\n");
  const value = useMemo<Value | null>(
    () =>
      can
        ? { marked: new Set(key ? key.split("\n") : []), set: (id, on) => latest.current?.(id, on) }
        : null,
    [can, key],
  );
  return <BookmarkContext.Provider value={value}>{children}</BookmarkContext.Provider>;
}

/**
 * Bookmark or unbookmark, in a balloon's buttons. Shown under a tapped balloon
 * on a touch screen; a swipe and the right click menu press it everywhere.
 */
export function BookmarkButton({ id }: { id: string }) {
  const t = useT();
  const bookmarks = useContext(BookmarkContext);
  if (!bookmarks) return null;
  const on = bookmarks.marked.has(id);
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
        bookmarks.set(id, !on);
      }}
    >
      {on ? <BookmarkMinus size={13} /> : <Bookmark size={13} />}
    </button>
  );
}

/** The small mark on a bookmarked message's balloon. */
export function BookmarkMark({ id }: { id: string }) {
  const t = useT();
  if (!useContext(BookmarkContext)?.marked.has(id)) return null;
  return (
    <span className="bookmark-mark" role="img" aria-label={t("bookmark.title")}>
      <Bookmark size={11} />
    </span>
  );
}
