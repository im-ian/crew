import { describe, expect, it } from "vitest";
import { bookmarkDay, shownBookmarks } from "./bookmarkList";
import type { AgentInfo, BookmarkItem } from "./types";

const item = (agent: string, id: string, ts: number): BookmarkItem =>
  ({ agent, id, ts, at: 0, mine: false, preview: id });
const bot = (id: string, bookmarks?: string[]) => ({ id, bookmarks }) as AgentInfo;

describe("the bookmark list", () => {
  it("orders by when the message was sent and drops what is no longer bookmarked", () => {
    const items = [item("a", "old", 1), item("b", "new", 3), item("a", "off", 2), item("gone", "x", 4)];
    const shown = shownBookmarks(items, [bot("a", ["old"]), bot("b", ["new"])]);
    expect(shown.map((i) => i.id)).toEqual(["new", "old"]);
  });

  it("splits the days at midnight", () => {
    const now = new Date(2026, 11, 30, 0, 10).getTime();
    expect(bookmarkDay(new Date(2026, 11, 30, 0, 0).getTime(), now)).toBe("today");
    expect(bookmarkDay(new Date(2026, 11, 29, 23, 59).getTime(), now)).toBe("yesterday");
    expect(bookmarkDay(new Date(2026, 11, 29, 0, 0).getTime(), now)).toBe("yesterday");
    expect(bookmarkDay(new Date(2026, 11, 28, 23, 59).getTime(), now)).toBe("earlier");
  });
});
