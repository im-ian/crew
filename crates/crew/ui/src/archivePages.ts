import { useEffect, useRef, useState } from "react";
import { api } from "./api";
import type { ArchiveCursor, ArchiveItem, ArchivePage, ArchiveTab } from "./archive";

/** Rows a page of the 보관함 brings. */
export const ARCHIVE_PAGE = 60;
/** The most the daemon sends at once (`archive_index::MAX_PAGE`). */
const MOST = 200;

export type ArchiveSheet = ArchivePage & { id: string; tab: ArchiveTab };

type Ask = { agent: string; tab: ArchiveTab; query: string };

/** The first `count` rows of a tab, in as many pages as they take. */
async function firstRows(ask: Ask, count: number): Promise<ArchivePage> {
  let after: ArchiveCursor | null = null;
  let first: ArchivePage | null = null;
  const items: ArchiveItem[] = [];
  do {
    const page: ArchivePage = await api.archiveItems({ ...ask, team: true, after, limit: Math.min(MOST, count - items.length) });
    first ??= page;
    items.push(...page.items);
    after = page.next;
  } while (after && items.length < count);
  return { items, pinned: first.pinned, counts: first.counts, next: after };
}

/**
 * The open sheet's rows, a page at a time from the daemon's index, and every
 * file of it that is gone. `stamp` changes when the open chat does: what is
 * shown is then asked for again, a moment after the chat settles.
 */
export function useArchivePages({
  open,
  id,
  tab,
  query,
  stamp,
}: {
  open: boolean;
  id: string | null;
  tab: ArchiveTab;
  query: string;
  stamp: string;
}) {
  const [sheet, setSheet] = useState<ArchiveSheet | null>(null);
  const [gone, setGone] = useState<{ id: string; items: ArchiveItem[] } | null>(null);
  const asked = useRef(0);
  const held = useRef<ArchiveSheet | null>(null);
  held.current = sheet;
  const loading = useRef(false);
  // What did not come: the rows from the top, or the page after them.
  const [failed, setFailed] = useState<{ id: string; tab: ArchiveTab; what: "rows" | "more" } | null>(null);

  function load(count: number) {
    if (!id) return;
    const n = ++asked.current;
    loading.current = false;
    setFailed(null);
    firstRows({ agent: id, tab, query }, count).then(
      (page) => n === asked.current && setSheet({ ...page, id, tab }),
      () => n === asked.current && setFailed({ id, tab, what: "rows" }),
    );
  }

  function loadGone() {
    if (!id) return;
    api.archiveItems({ agent: id, team: true, tab: "gone", query: "", after: null, limit: 1 }).then(
      (page) => setGone({ id, items: page.items }),
      () => {},
    );
  }

  /** Again, as far down as the reader has come. */
  function reload() {
    load(Math.max(ARCHIVE_PAGE, held.current?.items.length ?? 0));
    loadGone();
  }

  function more() {
    const now = held.current;
    if (!id || !now?.next || loading.current || now.id !== id || now.tab !== tab) return;
    loading.current = true;
    setFailed(null);
    const n = asked.current;
    api.archiveItems({ agent: id, team: true, tab, query, after: now.next, limit: ARCHIVE_PAGE }).then(
      (page) => {
        if (n !== asked.current) return;
        loading.current = false;
        setSheet((had) => had && { ...had, items: [...had.items, ...page.items], counts: page.counts, next: page.next });
      },
      () => {
        if (n !== asked.current) return;
        loading.current = false;
        setFailed({ id, tab, what: "more" });
      },
    );
  }

  useEffect(() => {
    if (open) load(ARCHIVE_PAGE);
    return () => {
      asked.current += 1;
    };
  }, [open, id, tab, query]);

  useEffect(() => {
    if (open) loadGone();
  }, [open, id]);

  const seen = useRef({ id, stamp });
  useEffect(() => {
    const before = seen.current;
    seen.current = { id, stamp };
    // Another chat is not this one changing.
    if (!open || before.id !== id || before.stamp === stamp) return;
    const timer = setTimeout(reload, 800);
    return () => clearTimeout(timer);
  }, [stamp]);

  const missed = failed && failed.id === id && failed.tab === tab ? failed.what : null;

  return {
    /** This bot's rows of this tab; null until they are in. */
    sheet: sheet && sheet.id === id && sheet.tab === tab ? sheet : null,
    /** This bot's counts, which every tab shares; null until they are known. */
    counts: sheet && sheet.id === id ? sheet.counts : null,
    gone: gone && gone.id === id ? gone.items : [],
    /** What could not be loaded, until it is asked for again. */
    failed: missed,
    retry: missed === "more" ? more : reload,
    more,
    reload,
  };
}
