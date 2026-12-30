import { useEffect, useState } from "react";
import { api } from "./api";
import { isMarked } from "./bookmarkHold";
import { plainText } from "./reply";
import type { AgentInfo, BookmarkItem } from "./types";

/** What the list keeps while the app runs, so going back is where it was left. */
export type BookmarkMemo = { bot: string | null; query: string; scroll: number };

/** Changes whenever any chat's bookmarks do, from this window or another. */
function signature(agents: readonly AgentInfo[]): string {
  return agents
    .filter((a) => a.bookmarks?.length || a.bookmarked_parts?.length)
    .map((a) => `${a.id}:${JSON.stringify([a.bookmarks, a.bookmarked_parts])}`)
    .join(";");
}

/**
 * The lines still bookmarked, newest message first. The agents say what is
 * bookmarked, so one taken off leaves before the list is read again.
 */
export function shownBookmarks(
  items: readonly BookmarkItem[],
  agents: readonly AgentInfo[],
): BookmarkItem[] {
  const bots = new Map(agents.map((a) => [a.id, a]));
  return items
    .filter((i) => {
      const bot = bots.get(i.agent);
      return bot && isMarked(bot, i.id, i.part);
    })
    .sort((a, b) => b.ts - a.ts);
}

/**
 * The list's lines: the pictures of one message share a line, where the first of
 * them stands. Everything else is a line of its own.
 */
export function bookmarkLines(items: readonly BookmarkItem[]): BookmarkItem[][] {
  const albums = new Map<string, BookmarkItem[]>();
  const lines: BookmarkItem[][] = [];
  for (const item of items) {
    const key = item.part?.kind === "image" ? JSON.stringify([item.agent, item.id]) : null;
    const album = key ? albums.get(key) : undefined;
    if (album) {
      album.push(item);
      continue;
    }
    const line = [item];
    if (key) albums.set(key, line);
    lines.push(line);
  }
  return lines;
}

/**
 * A preview without its markdown marks. The daemon folds it to one line and
 * may cut it, so heading marks sit mid-line and a mark can lose its pair.
 */
export function previewWords(preview: string): string {
  let words = preview.replace(/(^|\s)#{2,6}\s+/g, "$1");
  if (preview.endsWith("…")) words = words.replace(/!?\[([^\]]*)\]\([^)]*…$/, "$1…");
  words = plainText(words);
  return preview.endsWith("…") ? words.replace(/\*\*|~~|`/g, "") : words;
}

export type BookmarkDay = "today" | "yesterday" | "earlier";

export function bookmarkDay(ts: number, now: number): BookmarkDay {
  const day = new Date(now);
  day.setHours(0, 0, 0, 0);
  if (ts >= day.getTime()) return "today";
  // By the calendar, not by 24 hours: a day with a clock change is longer or shorter.
  day.setDate(day.getDate() - 1);
  return ts >= day.getTime() ? "yesterday" : "earlier";
}

/**
 * The list as read from the daemon, which also gives the sidebar its count.
 * Read again when it opens, when any bookmark changes, and once a press here
 * is saved (`saves`): a read asked for before that may not have it. A failed
 * read keeps what was there and says so.
 */
export function useBookmarkList(open: boolean, agents: readonly AgentInfo[], saves: number) {
  const [items, setItems] = useState<BookmarkItem[] | null>(null);
  const [failed, setFailed] = useState(false);
  const [tries, setTries] = useState(0);
  const sig = signature(agents);
  useEffect(() => {
    let live = true;
    api.bookmarks().then(
      (list) => {
        if (!live) return;
        setItems(list);
        setFailed(false);
      },
      () => {
        if (live) setFailed(true);
      },
    );
    return () => {
      live = false;
    };
  }, [open, sig, saves, tries]);
  return { items, failed, retry: () => setTries((n) => n + 1) };
}
