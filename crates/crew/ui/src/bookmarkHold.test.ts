import { describe, expect, it } from "vitest";
import { holdMarks } from "./bookmarkHold";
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
