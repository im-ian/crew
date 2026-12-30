import { describe, expect, it } from "vitest";
import { bookmarkDay, bookmarkLines, previewWords, shownBookmarks } from "./bookmarkList";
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

  it("keeps a picture and a card only while that part is bookmarked", () => {
    const picture = { kind: "image", path: "/a.png" } as const;
    const items = [
      { ...item("a", "m", 3), part: picture },
      { ...item("a", "m", 2), part: { kind: "card" } as const },
      item("a", "m", 1),
    ];
    const agent = { ...bot("a"), bookmarked_parts: [{ id: "m", part: picture }] };
    expect(shownBookmarks(items, [agent]).map((i) => i.part)).toEqual([picture]);
  });

  it("puts the pictures of one message on one line", () => {
    const shot = (id: string, path: string) => ({ ...item("a", id, 1), part: { kind: "image", path } as const });
    const lines = bookmarkLines([
      shot("m", "/1.png"),
      { ...item("a", "m", 1), part: { kind: "card" } },
      item("a", "m", 1),
      shot("m", "/2.png"),
      shot("n", "/1.png"),
    ]);
    expect(lines.map((l) => l.map((i) => i.part?.kind ?? "words"))).toEqual([
      ["image", "image"],
      ["card"],
      ["words"],
      ["image"],
    ]);
  });

  it("takes the markdown marks off a preview, cut ones too", () => {
    expect(previewWords("`a → b` 로 **바꿨어요**. [문서](https://x.dev)")).toBe("a → b 로 바꿨어요. 문서");
    expect(previewWords("## 결과 다 됐어요. ### 다음 - 확인")).toBe("결과 다 됐어요. 다음 - 확인");
    expect(previewWords("**긴 굵은 글 `코드…")).toBe("긴 굵은 글 코드…");
    expect(previewWords("보기 [문서](https://x.dev/very/lo…")).toBe("보기 문서…");
    expect(previewWords("#924 는 issue_id 그대로")).toBe("#924 는 issue_id 그대로");
  });

  it("splits the days at midnight", () => {
    const now = new Date(2026, 11, 30, 0, 10).getTime();
    expect(bookmarkDay(new Date(2026, 11, 30, 0, 0).getTime(), now)).toBe("today");
    expect(bookmarkDay(new Date(2026, 11, 29, 23, 59).getTime(), now)).toBe("yesterday");
    expect(bookmarkDay(new Date(2026, 11, 29, 0, 0).getTime(), now)).toBe("yesterday");
    expect(bookmarkDay(new Date(2026, 11, 28, 23, 59).getTime(), now)).toBe("earlier");
  });
});
