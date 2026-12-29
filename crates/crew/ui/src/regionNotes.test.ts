import { describe, expect, it } from "vitest";
import { setHomeDir } from "./homeDir";
import { regionNote } from "./pictureRegions";
import { splitReplies, wrapReplies } from "./reply";
import { imageDest, pictureKey, regionCopy, sentRegions } from "./regionNotes";

describe("pictureKey", () => {
  it("treats a space, %20, parentheses and Korean as the same path", () => {
    expect(pictureKey("/tmp/a%20b.png")).toBe(pictureKey("/tmp/a b.png"));
    expect(pictureKey("</tmp/화면 (1).png>")).toBe("/tmp/화면 (1).png");
    expect(pictureKey("< /tmp/화면 (1).png >")).toBe("/tmp/화면 (1).png");
    expect(pictureKey("file:///tmp/a%20b.png")).toBe("/tmp/a b.png");
    expect(pictureKey("/tmp/%2520.png")).toBe("/tmp/%20.png");
    expect(pictureKey("/tmp/a.png")).not.toBe(pictureKey("/other/a.png"));
  });
});

describe("sentRegions", () => {
  const note = regionNote(40, 20, [{ x: 1, y: 2, w: 3, h: 4, text: "버튼이 작아요." }], "/tmp/marked.png");
  const empty = regionNote(
    40,
    20,
    [
      { x: 1, y: 1, w: 2, h: 2 },
      { x: 3, y: 3, w: 2, h: 2 },
    ],
    "/tmp/marked.png",
  );

  it("hides a quote whose picture is attached, and keeps the words", () => {
    const text = wrapReplies("전체적으로\n\n![order.png](/tmp/a%20b.png)", [
      { id: "", from: "picture", snippet: "/tmp/a b.png", regions: note },
    ]);
    const { replies, body } = splitReplies(text);
    const sent = sentRegions(replies, body);
    expect(sent.hidden).toEqual([0]);
    expect(sent.badges).toEqual([]);
    expect(sent.groups[0]?.boxes[0]?.text).toBe("버튼이 작아요.");
    expect(imageDest("[clip](/tmp/a.mp4 \"video\")")).toBeNull();
  });

  it("counts marks that have no words, and leaves a different file quoted", () => {
    const text = wrapReplies("![order.png](/other/a.png)", [
      { id: "", from: "picture", snippet: "/tmp/a.png", regions: empty },
    ]);
    const { replies, body } = splitReplies(text);
    const sent = sentRegions(replies, body);
    expect(sent.hidden).toEqual([]);
    expect(sent.groups).toEqual([]);
    expect(sent.badges).toEqual([]);
    expect(regionCopy([{ boxes: [{ n: 4, x: 0, y: 0, w: 1, h: 1, text: "  " }] }], "표시만 했어요.")).toBe(
      "4. 표시만 했어요.",
    );
  });

  it("puts a count on the attached picture when every box is empty", () => {
    const text = wrapReplies("![order.png](</tmp/화면 (1).png>)", [
      { id: "", from: "picture", snippet: "/tmp/화면 (1).png", regions: empty },
    ]);
    const { replies, body } = splitReplies(text);
    const sent = sentRegions(replies, body);
    expect(sent.hidden).toEqual([0]);
    expect(sent.groups).toEqual([]);
    expect(sent.badges).toEqual([{ key: "/tmp/화면 (1).png", count: 2 }]);
  });

  it("matches a Windows path and a home path the way an attachment does", () => {
    const win = wrapReplies("![a.png](C:\\Users\\me\\a%20b.png)", [
      { id: "", from: "picture", snippet: "C:\\Users\\me\\a b.png", regions: note },
    ]);
    expect(sentRegions(splitReplies(win).replies, splitReplies(win).body).hidden).toEqual([0]);
    setHomeDir("/Users/me");
    try {
      const home = wrapReplies("![a.png](/Users/me/pics/a.png)", [
        { id: "", from: "picture", snippet: "~/pics/a.png", regions: note },
      ]);
      const sent = sentRegions(splitReplies(home).replies, splitReplies(home).body);
      expect(sent.hidden).toEqual([0]);
      expect(sent.groups[0]?.key).toBe("/Users/me/pics/a.png");
    } finally {
      setHomeDir(null);
    }
  });
});
