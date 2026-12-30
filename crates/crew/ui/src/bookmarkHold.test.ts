import { describe, expect, it } from "vitest";
import { holdMarks, isMarked, samePicture } from "./bookmarkHold";
import type { AgentInfo } from "./types";

const list = (...bookmarks: string[]) => [{ id: "dev", bookmarks } as AgentInfo];
const shown = (agents: AgentInfo[]) => agents[0].bookmarks ?? [];

describe("a bookmark press against the bot list", () => {
  it("stays over a list asked for before it was saved", () => {
    const marks = holdMarks();
    const before = marks.ask();
    const press = marks.press("dev", "a", true);
    const during = marks.ask();
    expect(shown(marks.apply(list(), before))).toEqual(["a"]);
    press.kept();
    expect(shown(marks.apply(list(), during))).toEqual(["a"]);
    // Asked for afterwards: the daemon's word again.
    expect(shown(marks.apply(list(), marks.ask()))).toEqual([]);
  });

  it("holds a picture and a card apart from the message's words", () => {
    const marks = holdMarks();
    marks.press("dev", "a", true, { kind: "image", path: "/a.png" });
    marks.press("dev", "a", true, { kind: "card" });
    const [bot] = marks.apply(list("a"), marks.ask());
    expect(bot.bookmarks).toEqual(["a"]);
    expect(bot.bookmarked_parts).toEqual([
      { id: "a", part: { kind: "image", path: "/a.png" } },
      { id: "a", part: { kind: "card" } },
    ]);
  });

  it("takes two spellings of a picture's name for one", () => {
    const marks = holdMarks();
    marks.press("dev", "a", true, { kind: "image", path: "/my%20shot.png" });
    marks.press("dev", "a", true, { kind: "image", path: "/my shot.png" });
    expect(marks.apply(list(), marks.ask())[0].bookmarked_parts).toHaveLength(1);
  });

  it("does not let an earlier refusal undo a later press", () => {
    const marks = holdMarks();
    const first = marks.press("dev", "a", true);
    const second = marks.press("dev", "a", false);
    expect(first.refused()).toBeNull();
    expect(shown(marks.apply(list("a"), marks.ask()))).toEqual([]);
    second.kept();
  });

  it("goes back to what was last saved when the latest is refused", () => {
    const marks = holdMarks();
    const first = marks.press("dev", "a", true);
    const second = marks.press("dev", "a", false);
    first.refused();
    // Nothing was ever saved, so it was off.
    expect(second.refused()).toBe(false);
    const third = marks.press("dev", "b", true);
    third.kept();
    const fourth = marks.press("dev", "b", false);
    expect(fourth.refused()).toBe(true);
  });
});

describe("a picture path spelled two ways", () => {
  // As the message writes it, and as a rendered page holds it.
  const written = "/tmp/화면 모음/첫 그림.png";
  const escaped = encodeURI(written);
  const listed = (path?: string): AgentInfo[] => [
    { id: "dev", bookmarked_parts: path ? [{ id: "a", part: { kind: "image", path } }] : [] } as unknown as AgentInfo,
  ];
  const marked = (agents: AgentInfo[], path: string) => isMarked(agents[0], "a", { kind: "image", path });

  it("is one bookmark from the press, through the list, to taking it off", () => {
    const marks = holdMarks();
    const add = marks.press("dev", "a", true, { kind: "image", path: escaped });
    add.kept();
    // The daemon keeps it as the message writes it.
    const after = marks.apply(listed(written), marks.ask());
    expect(marked(after, escaped)).toBe(true);
    expect(marked(after, written)).toBe(true);
    const remove = marks.press("dev", "a", false, { kind: "image", path: escaped });
    const during = marks.apply(listed(written), marks.ask());
    expect(during[0].bookmarked_parts).toEqual([]);
    remove.kept();
    expect(marked(marks.apply(listed(), marks.ask()), escaped)).toBe(false);
  });

  it("keeps a plus and a name with a percent sign as they are", () => {
    expect(samePicture("/a+b.png", "/a b.png")).toBe(false);
    expect(samePicture("/100%.png", "/100%.png")).toBe(true);
    expect(samePicture("/a%20b.png", "/a b.png")).toBe(true);
  });
});
