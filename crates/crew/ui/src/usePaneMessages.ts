import { useEffect, useState } from "react";
import { api } from "./api";
import { waiting } from "./messagePage";
import { keepSame } from "./stableList";
import { PAGE_ROWS } from "./useCrew";
import type { ChatMessage } from "./types";
import { HIDDEN_POLL_MS } from "./pollPace";
import { usePageHidden } from "./usePageHidden";

/**
 * The newest page, after the older rows already held: a half that was read far
 * up keeps those lines. A page that does not start inside what is held (a new
 * or reset chat) stands alone. Held rows from before `cut` were removed by the
 * retention setting and go, but for what the daemon keeps.
 */
export function afterOlder(held: ChatMessage[], page: ChatMessage[], cut = 0): ChatMessage[] {
  const at = page.length ? held.findIndex((m) => m.id === page[0].id) : -1;
  if (at <= 0) return page;
  const older = held.slice(0, at).filter((m) => !cut || m.ts >= cut || m.queued || waiting(m));
  return [...older, ...page];
}

/**
 * The rows of one split half. The open chat's rows come from `live`, which
 * also keeps them here; the other half polls its own bot, faster while it
 * works. Null until the first rows for `id` are in.
 */
export function usePaneMessages(
  id: string | null,
  live: ChatMessage[] | null,
  hot: boolean,
): ChatMessage[] | null {
  const [held, setHeld] = useState<{ id: string | null; rows: ChatMessage[] }>({
    id: null,
    rows: [],
  });

  useEffect(() => {
    if (!id || !live) return;
    setHeld((cur) => (cur.id === id && cur.rows === live ? cur : { id, rows: live }));
  }, [id, live]);

  const polling = !!id && !live;
  const hidden = usePageHidden();
  useEffect(() => {
    if (!polling || !id) return;
    let cancelled = false;
    let busy = false;
    // What named the rows held: rows that have not changed do not come again.
    let rev: string | undefined;
    const tick = async () => {
      if (busy) return;
      busy = true;
      // The end of that chat, as the open one loads it.
      const page = await api.getMessagesPage(id, { tail: PAGE_ROWS, rev }).catch(() => null);
      busy = false;
      if (cancelled || !page || page.unchanged) return;
      rev = page.rev;
      setHeld((cur) => ({ id, rows: cur.id === id ? keepSame(cur.rows, afterOlder(cur.rows, page.messages, page.cut)) : page.messages }));
    };
    void tick();
    const timer = window.setInterval(() => void tick(), hidden ? HIDDEN_POLL_MS : hot ? 300 : 2000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [id, polling, hot, hidden]);

  return held.id === id && id ? held.rows : null;
}
