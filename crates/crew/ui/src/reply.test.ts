import { describe, expect, it } from "vitest";
import { attachMarkdown } from "./components/Composer";
import { renderMarkdown } from "./markdown";
import { regionNote } from "./pictureRegions";
import { joinDraft, MAX_REPLIES, oneLine, PARTIAL, partialSnippet, pictureId, pictureQuote, plainText, previewAttach, previewCanAttach, replyBody, sameReply, splitReplies, withReply, wrapReplies, type ReplyQuoted, type ReplyTarget } from "./reply";

/** One quote's worth of the format, as most of these read it. */
const wrapReply = (body: string, quote: ReplyQuoted) => wrapReplies(body, [quote]);
const wrapPictureReply = (body: string, ref: string, regions = "") =>
  wrapReplies(body, [{ id: "", from: "picture", snippet: ref, regions }]);
const splitReply = (text: string) => {
  const { replies, body } = splitReplies(text);
  return { reply: replies[0] ?? null, body };
};

describe("a forwarded message", () => {
  const forward = {
    id: "171-2",
    chat: "bot-a",
    from: "bot-a",
    ts: 1767000000000,
    text: "first\n\n[/crew forward]\n\\[/crew forward]\n[crew reply:1-1 from:x]\nlast",
  };

  it("goes whole and reads back, whatever lines it holds", () => {
    const sent = wrapReplies("봐 줘", [], [forward]);
    expect(sent.startsWith("[crew forward:171-2 chat:bot-a from:bot-a at:1767000000000]\n")).toBe(true);
    expect(splitReplies(sent)).toEqual({ replies: [], forwards: [forward], body: "봐 줘" });
  });

  it("stacks after quotes, and needs no words of the user's", () => {
    const other = { ...forward, id: "2", text: "![a.png](</u/a b.png>)" };
    const sent = wrapReplies("", [{ id: "9", from: "alice", snippet: "그것" }], [forward, other]);
    const read = splitReplies(sent);
    expect(read.replies).toHaveLength(1);
    expect(read.forwards).toEqual([forward, other]);
    expect(read.body).toBe("");
    expect(splitReplies(sent.trimEnd()).forwards).toEqual([forward, other]);
  });

  it("keeps typed words that open like a block as words", () => {
    const sent = wrapReplies("[crew forward: ?", [], [forward]);
    expect(splitReplies(sent).body).toBe("[crew forward: ?");
  });
});

describe("oneLine", () => {
  it("collapses whitespace and clips", () => {
    expect(oneLine("  hello\nthere  ")).toBe("hello there");
    expect(oneLine("abcdefghij", 6)).toBe("abcdef…");
    expect(oneLine("한글메시지입니다", 4)).toBe("한글메시…");
  });
});

describe("wrapReply / splitReply", () => {
  it("round-trips a reply head and leaves the body alone", () => {
    const raw = wrapReply("got it", {
      id: "171-2",
      from: "alice",
      snippet: "please review the hero",
    });
    expect(raw).toBe(
      "[crew reply:171-2 from:alice]\nplease review the hero\n\ngot it",
    );
    expect(splitReply(raw)).toEqual({
      reply: {
        id: "171-2",
        from: "alice",
        snippet: "please review the hero",
      },
      body: "got it",
    });
    expect(replyBody(raw)).toBe("got it");
  });

  it("keeps a block the user typed as their own words", () => {
    const typed = wrapReply("ok", { id: "1-1", from: "bob", snippet: "hi" });
    const sent = wrapReply(typed, { id: "9-9", from: "cara", snippet: "later" });
    expect(splitReplies(sent)).toEqual({ replies: [{ id: "9-9", from: "cara", snippet: "later" }], forwards: [], body: typed });
  });

  it("leaves ordinary text alone", () => {
    expect(splitReply("hello")).toEqual({ reply: null, body: "hello" });
    expect(splitReply("[crew from:user]\nhello")).toEqual({
      reply: null,
      body: "[crew from:user]\nhello",
    });
  });

  it("keeps a from value that contains a colon", () => {
    const raw = wrapReply("on it", {
      id: "2-1",
      from: "to:beta",
      snippet: "ping",
    });
    expect(splitReply(raw).reply).toEqual({
      id: "2-1",
      from: "to:beta",
      snippet: "ping",
    });
  });
});

describe("plainText", () => {
  it("drops markdown marks and joins list items with a dot", () => {
    expect(
      plainText(
        "**다음 할 일**\n- 던전 층을 열지만 남았어요.\n- `queue`에 넣을게요. [보드](https://x.dev)에서 봐요.",
      ),
    ).toBe("다음 할 일 · 던전 층을 열지만 남았어요. · queue에 넣을게요. 보드에서 봐요.");
  });

  it("keeps a heading apart and a paragraph's lines together", () => {
    expect(plainText("## Plan\nfirst line\nsecond line\n\n1. one\n2) two")).toBe(
      "Plan · first line second line · one · two",
    );
  });

  it("leaves words with underscores, hyphens and lone stars alone", () => {
    expect(plainText("snake_case_name stays, 1 - 2 = -1, 3 * 4")).toBe(
      "snake_case_name stays, 1 - 2 = -1, 3 * 4",
    );
    expect(plainText("an *em* word and _this_ one, ~~gone~~ \\*kept\\*")).toBe(
      "an em word and this one, gone *kept*",
    );
  });

  it("skips code fences and quote marks", () => {
    expect(plainText("> quoted\n```ts\nconst a = 1;\n```")).toBe("quoted const a = 1;");
  });

  it("only loses the marks of a snippet stored on one line", () => {
    expect(plainText("**다음 할 일** - 던전 층")).toBe("다음 할 일 - 던전 층");
  });
});

describe("wrapReply snippet", () => {
  it("stores the plain words of the quoted message", () => {
    const raw = wrapReply("ok", { id: "1-1", from: "bob", snippet: "**Next**\n- ship it" });
    expect(splitReply(raw).reply?.snippet).toBe("Next · ship it");
  });

  it("keeps a whole message at 80 characters", () => {
    const words = "가".repeat(90);
    const raw = wrapReply("네", { id: "1-1", from: "bob", snippet: words });
    const snippet = splitReply(raw).reply?.snippet ?? "";
    expect(oneLine(words)).toHaveLength(81);
    expect(snippet).toBe("가".repeat(80) + "…");
    expect(snippet.endsWith("…")).toBe(true);
  });
});

describe("a quote of dragged words", () => {
  const reply = { id: "1-2", from: "alice", partial: true as const };

  it("keeps marks, and does not stop at 80", () => {
    const code = "const a = b_c * #not";
    const raw = wrapReply("봐 줘", { ...reply, snippet: code });
    const parsed = splitReply(raw);
    expect(parsed.reply?.partial).toBe(true);
    expect(parsed.reply?.snippet).toBe(code);
    expect(parsed.reply?.from).toBe("alice");
    expect(parsed.body).toBe("봐 줘");
    expect(raw.startsWith("[crew reply:1-2 from:alice part]\n")).toBe(true);
  });

  it("sends up to 1000 graphemes and marks the cut", () => {
    expect(partialSnippet("a".repeat(PARTIAL))).toBe("a".repeat(PARTIAL));
    expect(partialSnippet("한".repeat(PARTIAL + 3))).toBe("한".repeat(PARTIAL) + "…");
    const tech = "👩‍💻";
    expect([...tech].length).toBeGreaterThan(1);
    const fits = "a".repeat(PARTIAL - 1) + tech;
    expect(partialSnippet(fits)).toBe(fits);
    const mixed = "a".repeat(PARTIAL) + tech;
    expect(partialSnippet(mixed)).toBe("a".repeat(PARTIAL) + "…");
    expect(partialSnippet(mixed).includes("\u{1f469}")).toBe(false);
  });

  it("round-trips blank lines, quotes, and brackets", () => {
    const quote = 'line "one"\n\n[crew reply:nope from:x]\n[/crew reply]\nend';
    const raw = wrapReply("다음", { ...reply, snippet: quote });
    const parsed = splitReply(raw);
    expect(parsed.reply?.snippet).toBe(quote);
    expect(parsed.body).toBe("다음");
    expect(splitReply(raw).reply?.from).toBe("alice");
  });

  it("keeps a draft and adds the explain line after it", () => {
    expect(joinDraft("", "이 부분을 쉽게 설명해 줘.")).toBe("이 부분을 쉽게 설명해 줘.");
    expect(joinDraft("  \n", "이 부분을 쉽게 설명해 줘.")).toBe("이 부분을 쉽게 설명해 줘.");
    expect(joinDraft("아까 쓴 글", "이 부분을 쉽게 설명해 줘.")).toBe("아까 쓴 글\n이 부분을 쉽게 설명해 줘.");
    expect(joinDraft("아까 쓴 글\n", "이 부분을 쉽게 설명해 줘.")).toBe("아까 쓴 글\n이 부분을 쉽게 설명해 줘.");
  });

  it("is what a dragged reply is sent as, and a whole message stays plain", () => {
    const dragged = { id: "1-2", from: "alice", who: "앨리스", text: "const x = 1;\n\n**keep**", partial: true };
    expect(withReply("네", [dragged], null, false)).toBe(wrapReply("네", { id: "1-2", from: "alice", snippet: dragged.text, partial: true }));
    const whole = { id: "1-2", from: "alice", who: "앨리스", text: "**keep**" };
    expect(splitReply(withReply("네", [whole], null, false)).reply?.snippet).toBe("keep");
  });
});

describe("a reply to a picture", () => {
  it("quotes the picture as it is, without cutting or marking up its path", () => {
    const path = "/Users/me/Pictures/screen_shot_2026_12_03_with_a_rather_long_name_that_is_over_eighty_characters.png";
    const raw = wrapPictureReply("이 부분 고쳐 줘", path);
    expect(raw).toBe(`[crew reply:${pictureId(path)} from:picture]\n${path}\n\n이 부분 고쳐 줘`);
    const { reply, body } = splitReply(raw);
    expect(body).toBe("이 부분 고쳐 줘");
    expect(reply?.from).toBe("picture");
    expect(reply?.snippet).toBe(path);
  });

  it("adds the drawn boxes after the quote, and leaves the message alone when there are none", () => {
    const path = "/a.png";
    const plain = withReply("1번은 제목", [], { ref: path }, false);
    expect(plain).toBe(wrapPictureReply("1번은 제목", path));
    const note = regionNote(400, 200, [{ x: 10, y: 20, w: 30, h: 40 }], "/tmp/marked.png");
    const raw = withReply("1번은 제목", [], { ref: path }, false, note);
    expect(splitReply(raw).reply?.snippet).toBe(path);
    expect(raw).toContain(`${note}\n\n1번은 제목`);
    expect(splitReply(raw).body).toBe("1번은 제목");
    expect(withReply("1번은 제목", [], { ref: path }, false, "  ")).toBe(plain);
  });

  it("gives the same id to the same picture and another to another", () => {
    expect(pictureId("/a/b.png")).toBe(pictureId("/a/b.png"));
    expect(pictureId("/a/b.png")).not.toBe(pictureId("/a/c.png"));
    expect(pictureId("/a/b.png")).toMatch(/^pic-[0-9a-z]+$/);
  });

  it("reads what the quote points at: a path, a link, or only a name", () => {
    expect(pictureQuote({ from: "picture", snippet: "/Users/me/a b.png" })).toEqual({ ref: "/Users/me/a b.png", name: "a b.png", src: "path" });
    expect(pictureQuote({ from: "picture", snippet: "https://x.example/p/cat.jpg?w=2" })).toEqual({
      ref: "https://x.example/p/cat.jpg?w=2",
      name: "cat.jpg",
      src: "url",
    });
    expect(pictureQuote({ from: "picture", snippet: "노을" })).toEqual({ ref: "노을", name: "노을", src: "name" });
    expect(pictureQuote({ from: "picture", snippet: "C:\\Users\\me\\a.png" })).toEqual({
      ref: "C:\\Users\\me\\a.png",
      name: "a.png",
      src: "path",
    });
    expect(pictureQuote({ from: "alice", snippet: "/a.png" })).toBeNull();
    expect(pictureQuote(null)).toBeNull();
  });

  it("is what a note under an open preview is sent as, unless it says something else", () => {
    const looking = { ref: "/p/a.png" };
    expect(withReply("고쳐 줘", [], looking, false)).toBe(wrapPictureReply("고쳐 줘", "/p/a.png"));
    // Nothing open: the message as typed.
    expect(withReply("고쳐 줘", [], null, false)).toBe("고쳐 줘");
    // A command is not a note, and an edit keeps what it had.
    expect(withReply("/compact", [], looking, false)).toBe("/compact");
    expect(withReply("고쳐 줘", [], looking, true)).toBe("고쳐 줘");
    // A picked quote goes first and the picture under the preview after it.
    const msg = { id: "1-2", from: "alice", who: "앨리스", text: "리뷰 부탁" };
    expect(withReply("네", [msg], looking, false)).toBe(
      wrapReplies("네", [
        { id: "1-2", from: "alice", snippet: "리뷰 부탁" },
        { id: "", from: "picture", snippet: "/p/a.png" },
      ]),
    );
    expect(withReply("/compact", [msg], looking, false)).toBe(wrapReply("/compact", { id: "1-2", from: "alice", snippet: "리뷰 부탁" }));
    const pic = { id: pictureId("/p/b.png"), from: "picture", who: "", text: "/p/b.png" };
    // The same picture is not quoted twice.
    expect(withReply("네", [pic], { ref: "/p/b.png" }, false)).toBe(wrapPictureReply("네", "/p/b.png"));
  });

  it("keeps the drawn boxes off the words and on the quote", () => {
    const note = regionNote(2560, 1720, [{ x: 1284, y: 1019, w: 860, h: 98 }, { x: 5, y: 6, w: 7, h: 8 }], "/m/regions.png");
    const sent = wrapPictureReply("여기 고쳐 줘", "/p/a.png", note);
    // The bot still gets every line.
    expect(sent).toContain(note);
    const { reply, body } = splitReply(sent);
    expect(body).toBe("여기 고쳐 줘");
    expect(reply?.regions).toEqual({
      width: 2560,
      height: 1720,
      count: 2,
      boxes: [
        { n: 1, x: 1284, y: 1019, w: 860, h: 98, text: "" },
        { n: 2, x: 5, y: 6, w: 7, h: 8, text: "" },
      ],
      marked: "/m/regions.png",
      raw: note,
    });
    expect(pictureQuote(reply)?.regions?.count).toBe(2);
    // Boxes with no words leave an empty body.
    expect(splitReply(wrapPictureReply("", "/p/a.png", note)).body).toBe("");
  });

  it("keeps a blank line and a marked line inside a region's words", () => {
    const text = "한 줄\n\nmarked: 글\n```\n끝";
    const note = regionNote(400, 200, [{ x: 1, y: 2, w: 3, h: 4, n: 4, text }], "/m/r.png");
    const { reply, body } = splitReply(wrapPictureReply("전체적으로", "/p/a.png", note));
    expect(body).toBe("전체적으로");
    expect(reply?.regions?.boxes).toEqual([{ n: 4, x: 1, y: 2, w: 3, h: 4, text }]);
    expect(reply?.regions?.raw).toBe(note);
  });

  it("sends the boxes again when a picture reply is edited", () => {
    const note = regionNote(10, 10, [{ x: 1, y: 2, w: 3, h: 4 }], "/m/r.png");
    const { reply } = splitReply(wrapPictureReply("가", "/p/a.png", note));
    const target = { id: reply!.id, from: reply!.from, who: "", text: reply!.snippet, regions: reply!.regions };
    expect(withReply("나", [target], null, false)).toBe(wrapPictureReply("나", "/p/a.png", note));
  });

  it("leaves a picture reply that only looks like the boxes as typed", () => {
    for (const typed of ["image 3x4\nmarked: /x.png", "image 3x4\n1: x=1 y=2\nmarked: /x.png", "image 3x4\n1: x=1 y=2 w=3 h=4\nmarked: "]) {
      const { reply, body } = splitReply(wrapPictureReply(typed, "/p/a.png"));
      expect(reply?.regions).toBeUndefined();
      expect(body).toBe(typed);
    }
    // Another sender's reply never reads the lines as boxes.
    const note = regionNote(10, 10, [{ x: 1, y: 2, w: 3, h: 4 }], "/m/r.png");
    expect(splitReply(wrapReply(note, { id: "1-2", from: "alice", snippet: "x" })).body).toBe(note);
  });
});

describe("the picture on screen as an attachment", () => {
  const looking = (ref: string, name = "a.png", attach = true) => ({ name, ref, attach });

  it("takes a file or a web picture, and leaves a video, a sound, or a bare name", () => {
    expect(previewCanAttach("/Users/me/a.png", "image")).toBe(true);
    expect(previewCanAttach("/Users/me/a.heic", "image")).toBe(true);
    expect(previewCanAttach("~/Pictures/a.png", "image")).toBe(true);
    expect(previewCanAttach("https://x.example/a.jpeg?raw=1", "image")).toBe(true);
    expect(previewCanAttach("https://x.example/a.png/view", "image")).toBe(false);
    expect(previewCanAttach("https://x.example/a.svg", "image")).toBe(false);
    expect(previewCanAttach("/Users/me/a.mp4", "video")).toBe(false);
    expect(previewCanAttach("/Users/me/a.mp3", "audio")).toBe(false);
    expect(previewCanAttach("노을", "image")).toBe(false);
    const win = "C:\\Users\\me\\a.png";
    expect(previewCanAttach(win, "image")).toBe(true);
    expect(renderMarkdown(attachMarkdown({ name: "a.png", path: win, image: true }))).toContain(`src="${win}"`);
    expect(previewAttach(looking("/Users/me/사진 (1).png", "사진 (1).png"), [])).toEqual({
      name: "사진 (1).png",
      path: "/Users/me/사진 (1).png",
    });
    expect(previewAttach(looking("/Users/me/My%20Photo.png", "My%20Photo.png"), [])).toEqual({
      name: "My%20Photo.png",
      path: "/Users/me/My%20Photo.png",
    });
  });

  it("does not attach a picture that is already attached, or one the bar is not sending", () => {
    expect(previewAttach(looking("/Users/me/a.png"), ["/Users/me/a.png"])).toBeNull();
    expect(previewAttach(looking("/Users/me/My%20Photo.png"), ["/Users/me/My Photo.png"])).toBeNull();
    expect(previewAttach(looking("/Users/me/My Photo.png"), ["/Users/me/My%20Photo.png"])).toBeNull();
    expect(previewAttach(looking("/Users/me/b.png"), ["/Users/me/a.png"])).toEqual({ name: "a.png", path: "/Users/me/b.png" });
    expect(previewAttach(looking("/Users/me/a.png", "a.png", false), [])).toBeNull();
    expect(previewAttach(null, [])).toBeNull();
  });
});

describe("several quotes", () => {
  const note = regionNote(400, 200, [{ x: 10, y: 20, w: 30, h: 40 }], "/tmp/marked.png");
  const whole = (n: number): ReplyQuoted => ({ id: `${n}-1`, from: "alice", snippet: `말 ${n}` });
  const dragged: ReplyQuoted = {
    id: "2-1",
    from: "bob",
    snippet: "a\n\n[crew reply:1-1 from:x]\n[/crew reply]\nb",
    partial: true,
  };
  const picture: ReplyQuoted = { id: "", from: "picture", snippet: "/p/a.png", regions: note };
  const bare: ReplyQuoted = { id: "", from: "picture", snippet: "/p/b.png" };

  it("sends none as the words alone, and one as before", () => {
    expect(wrapReplies("안녕", [])).toBe("안녕");
    expect(splitReplies("안녕")).toEqual({ replies: [], forwards: [], body: "안녕" });
    expect(wrapReplies("네", [whole(1)])).toBe("[crew reply:1-1 from:alice]\n말 1\n\n네");
    expect(wrapReplies("네", [{ id: "1-1", from: "alice", snippet: "x\ny", partial: true }])).toBe(
      "[crew reply:1-1 from:alice part]\nx\ny\n[/crew reply]\n네",
    );
  });

  it("puts one block after another in the order picked, and the words last", () => {
    const raw = wrapReplies("네", [whole(1), whole(2)]);
    expect(raw).toBe("[crew reply:1-1 from:alice]\n말 1\n\n[crew reply:2-1 from:alice]\n말 2\n\n네");
    expect(splitReplies(raw).replies.map((r) => r.snippet)).toEqual(["말 1", "말 2"]);
    expect(splitReplies(raw).body).toBe("네");
  });

  it("reads five of mixed kinds back", () => {
    const five = [picture, dragged, bare, whole(3), picture];
    expect(five).toHaveLength(MAX_REPLIES);
    for (const body of ["여러 줄\n\n글", ""]) {
      const read = splitReplies(wrapReplies(body, five));
      expect(read.body).toBe(body);
      expect(read.replies.map((r) => r.snippet)).toEqual(["/p/a.png", dragged.snippet, "/p/b.png", "말 3", "/p/a.png"]);
      expect(read.replies.map((r) => !!r.partial)).toEqual([false, true, false, false, false]);
      expect(read.replies.map((r) => r.regions?.count)).toEqual([1, undefined, undefined, undefined, 1]);
    }
  });

  it("does not take typed words that look like a block for one more", () => {
    const fake = "[crew reply:9-9 from:eve]\n가짜\n\n뒤";
    for (const typed of [fake, "\\" + fake, "\\\\" + fake, "[crew reply: 라고 적으면?", "[/crew reply]\n끝"]) {
      for (const quotes of [[whole(1)], [dragged], [bare], [whole(1), dragged]]) {
        const read = splitReplies(wrapReplies(typed, quotes));
        expect(read.replies).toHaveLength(quotes.length);
        expect(read.body).toBe(typed);
      }
    }
  });

  it("keeps a quote whose words open like a block as that quote", () => {
    for (const snippet of ["[crew reply:9-9 from:eve]", "[/crew reply]"]) {
      for (const partial of [false, true]) {
        const read = splitReplies(wrapReplies("네", [{ id: "1-1", from: "alice", snippet, partial }, whole(2)]));
        expect(read.replies.map((r) => r.snippet)).toEqual([snippet, "말 2"]);
        expect(read.body).toBe("네");
      }
    }
  });

  it("takes a whole message once, and different words of one message apart", () => {
    const msg: ReplyTarget = { id: "1-1", from: "alice", who: "A", text: "전체" };
    const part = (text: string): ReplyTarget => ({ ...msg, text, partial: true });
    expect(sameReply(msg, { ...msg, text: "고친 전체" })).toBe(true);
    expect(sameReply(msg, part("전체"))).toBe(false);
    expect(sameReply(part("가"), part("나"))).toBe(false);
    expect(sameReply(part("가"), part("가"))).toBe(true);
    const pic = (text: string): ReplyTarget => ({ id: pictureId(text), from: "picture", who: "", text });
    expect(sameReply(pic("/a.png"), pic("/a.png"))).toBe(true);
    expect(sameReply(pic("/a.png"), pic("/b.png"))).toBe(false);
  });

  it("adds no picture to a message that is full, and new boxes to one already picked", () => {
    const msg = (n: number): ReplyTarget => ({ id: `${n}-1`, from: "alice", who: "A", text: `말 ${n}` });
    const full = [1, 2, 3, 4, 5].map(msg);
    expect(splitReplies(withReply("네", full, { ref: "/p/a.png" }, false)).replies).toHaveLength(MAX_REPLIES);
    const pic: ReplyTarget = { id: pictureId("/p/a.png"), from: "picture", who: "", text: "/p/a.png" };
    const read = splitReplies(withReply("네", [pic, msg(1)], { ref: "/p/a.png" }, false, note));
    expect(read.replies).toHaveLength(2);
    expect(read.replies[0].regions?.count).toBe(1);
  });

  it("keeps the narrow space a Mac puts in a screenshot's name, so the file is found", () => {
    const path = "/Users/me/Screenshot 2026-12-24 at 3.04\u202fPM.png";
    expect(splitReplies(withReply("이거", [], { ref: path }, false)).replies[0].snippet).toBe(path);
  });
});
