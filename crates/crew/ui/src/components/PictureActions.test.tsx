/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BotFeedback } from "../api";
import { resetFeedbackStore } from "../feedbackStore";
import { translate } from "../i18n";
import { installTapActions } from "../mobile";
import { groupPictureReplies, pictureTarget, splitReplies, withReply, type ReplyTarget } from "../reply";
import { keepsSideways, replyRow } from "../swipeReply";
import type { AgentInfo, ChatMessage } from "../types";
import { BubbleMenu } from "./BubbleMenu";
import { ChatThread } from "./ChatThread";
import { FileMenu } from "./FileMenu";
import { ReplyQuotes } from "./ReplyQuotes";

const { store, parsed } = vi.hoisted(() => ({ store: new Map<string, BotFeedback>(), parsed: vi.fn() }));

vi.mock("../pictureAlbum", async (original) => {
  const real = await original<typeof import("../pictureAlbum")>();
  return {
    ...real,
    pictureSources: (...args: Parameters<typeof real.pictureSources>) => (parsed(), real.pictureSources(...args)),
  };
});

vi.mock("../api", async (original) => {
  const real = await original<typeof import("../api")>();
  return {
    ...real,
    api: {
      ...real.api,
      feedbackGet: async (agent: string) => store.get(agent) ?? { marks: [] },
      feedbackRate: async (agent: string, id: string, up: boolean | null, reason: string, quote: string) => {
        const marks = (store.get(agent)?.marks ?? []).filter((m) => m.id !== id);
        if (up !== null) marks.push({ id, up, reason, quote, ts: 1 });
        store.set(agent, { marks });
        return { marks };
      },
      resolveFile: async (path: string) => ({ path, state: "exists" as const }),
      pathKinds: async (paths: string[]) => paths.map(() => "file" as const),
    },
  };
});

const { copyPicture, clipboard } = vi.hoisted(() => ({
  copyPicture: vi.fn<(src: string | Promise<string>, quarters?: number) => Promise<boolean>>(),
  clipboard: { can: true },
}));
vi.mock("../clipboard", async (original) => ({
  ...(await original<typeof import("../clipboard")>()),
  canWriteClipboardImage: () => clipboard.can,
}));
vi.mock("../pictureCopy", () => ({ copyPicture }));

vi.mock("../transport", async (original) => ({
  ...(await original<typeof import("../transport")>()),
  fileSrc: (path: string) => "file://" + path,
}));

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
window.matchMedia = ((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} })) as never;

const bot = { id: "a", name: "개발자", cli: "claude", status: "idle", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo;
const said = (text: string): ChatMessage => ({ id: "r1", role: "assistant", from: "a", ts: 3, text });
const mine = (text: string): ChatMessage => ({ id: "u1", role: "user", from: "user", ts: 3, text });
const PICS = "![a](/tmp/a.png)\n![b](/tmp/b.png)";

let root: Root;
let host: HTMLDivElement;
const onReply = vi.fn<(target: ReplyTarget) => void>();

const onBookmark = vi.fn();
const notify = vi.fn();
let shown = bot;

async function draw(message: ChatMessage) {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  await redraw(message);
}

/** The same thread with the message as it is now. */
async function redraw(message: ChatMessage) {
  await act(async () =>
    root.render(
      <>
        <ChatThread
          messages={[message]}
          agents={[shown]}
          selected="a"
          selectedKind="agent"
          currentAgent={shown}
          onBookmark={onBookmark}
          stick
          onStick={() => {}}
          onSelectAgent={() => {}}
          onReply={onReply}
        />
        <FileMenu openFile={() => {}} attach={() => null} notify={notify} />
        <BubbleMenu />
      </>,
    ),
  );
}

const $ = (at: string) => document.querySelector<HTMLElement>(at)!;
const all = (at: string) => [...document.querySelectorAll<HTMLElement>(at)];
/** Which of the gallery's cells wear a mark. */
const marked = () => all(".media-row .md-shot").map((cell) => !!cell.querySelector(".bookmark-mark:not(.bookmark-out)"));
const click = (el: Element) => act(async () => (el as HTMLElement).click());
const rightClick = (el: Element) =>
  act(async () => void el.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 5, clientY: 5 })));
const rows = (menu: string) => all(`${menu} .ctx button`).map((b) => b.textContent);
const marks = () => all(".rate-mark").map((m) => (m.closest(".media-row") ? "pictures" : "words"));

beforeEach(() => {
  store.clear();
  onReply.mockClear();
  onBookmark.mockClear();
  shown = bot;
  notify.mockClear();
  clipboard.can = true;
  copyPicture.mockReset().mockResolvedValue(true);
  act(() => resetFeedbackStore());
});

afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
});

describe("a message's pictures", () => {
  it("have their time, a reply to all of them and the reply's thumbs", async () => {
    await draw(said(`설명\n\n${PICS}`));
    const actions = $(".media-row > .msg-actions");
    expect(actions.querySelector(".msg-time")).not.toBeNull();
    expect(actions.querySelectorAll(".rate-btn")).toHaveLength(2);
    expect(actions.querySelectorAll(".copy-btn:not(.reply-btn):not(.rate-btn):not(.bookmark-btn)")).toHaveLength(0);
    await click(actions.querySelector(".reply-btn")!);
    expect(onReply.mock.lastCall![0].refs).toEqual(["/tmp/a.png", "/tmp/b.png"]);
  });

  it("of the user's have a reply and no thumbs", async () => {
    await draw(mine(PICS));
    expect(all(".media-row .rate-btn")).toHaveLength(0);
    await click($(".media-row .reply-btn"));
    expect(onReply.mock.lastCall![0].refs).toEqual(["/tmp/a.png", "/tmp/b.png"]);
  });

  it("offer a right-clicked picture alone above its file's rows", async () => {
    await draw(said(PICS));
    await rightClick(all(".media-row img")[1]);
    expect(rows(".file-menu").slice(0, 5)).toEqual(["답장", "클립보드에 복사", "북마크에 넣기", "좋아요", "아쉬워요"]);
    await click(all(".file-menu .ctx button")[0]);
    expect(onReply.mock.lastCall![0]).toMatchObject({ from: "picture", text: "/tmp/b.png" });
    expect(onReply.mock.lastCall![0].refs).toBeUndefined();
  });

  it("show the mark beside the thumb that was pressed, once", async () => {
    await draw(said(`설명\n\n${PICS}`));
    await click($(".media-row .rate-btn"));
    expect(marks()).toEqual(["pictures"]);
    // The words' own thumb shows the same state.
    const word = $(".bubble-stack .rate-btn");
    expect(word.getAttribute("aria-pressed")).toBe("true");
    // Pressing it takes the mark back, and pressing again puts it on the words.
    await click(word);
    await click($(".bubble-stack .rate-btn"));
    expect(marks()).toEqual(["words"]);
  });

  it("take the mark on a reply of pictures only", async () => {
    await draw(said(PICS));
    await click(all(".media-row .rate-btn")[1]);
    expect(marks()).toEqual(["pictures"]);
    expect(all(".rate-pop")).toHaveLength(1);
  });

  it("have their own row per group and one mark in a reply that goes back and forth", async () => {
    await draw(said(`하나\n\n![a](/tmp/a.png)\n\n둘\n\n![b](/tmp/b.png)`));
    const groups = all(".media-row");
    expect(groups).toHaveLength(2);
    await click(groups[0].querySelector(".reply-btn")!);
    expect(onReply.mock.lastCall![0]).toMatchObject({ from: "picture", text: "/tmp/a.png" });
    await click(groups[1].querySelector(".rate-btn")!);
    expect(all(".rate-mark")).toHaveLength(1);
    expect(all(".media-row")[1].querySelector(".rate-mark")).not.toBeNull();
    // The other group's thumb shows the same state.
    expect(all(".media-row")[0].querySelector(".rate-btn")!.getAttribute("aria-pressed")).toBe("true");
  });

  it("are not read again while the reply goes on being written", async () => {
    await draw(said(`${PICS}\n\n설명`));
    parsed.mockClear();
    await redraw(said(`${PICS}\n\n설명을 더 씁니다`));
    expect($(".bubble-stack").textContent).toContain("더 씁니다");
    expect(parsed).not.toHaveBeenCalled();
    await redraw(said(`${PICS}\n![c](/tmp/c.png)\n\n설명`));
    expect(parsed).toHaveBeenCalled();
  });

  it("leave the words' right click its thumbs", async () => {
    await draw(said(`설명\n\n${PICS}`));
    await rightClick($(".bubble-stack .bubble"));
    expect(rows(".bubble-menu")).toContain("좋아요");
  });

  it("are swiped as one, a gallery included", async () => {
    await draw(said(PICS));
    const img = $(".media-row .md-gallery img");
    expect(keepsSideways(img)).toBe(false);
    const hit = replyRow(img)!;
    expect(hit.bubble.className).toBe("msg-media");
    // Its bookmark button is what a swipe to the left presses.
    expect(hit.bookmark).not.toBeNull();
  });

  it("do not show their buttons for a tap that opens the preview", async () => {
    await draw(said(PICS));
    const off = installTapActions();
    await click($(".media-row img"));
    expect($(".media-row").classList.contains("show-actions")).toBe(false);
    off();
  });
});

const image = (path: string) => ({ kind: "image" as const, path });
const keeps = (...paths: string[]) => ({ ...bot, bookmarked_parts: paths.map((path) => ({ id: "r1", part: image(path) })) });

describe("a picture bookmark", () => {
  it("is taken of all of a group's pictures by its button, and off them again", async () => {
    await draw(said(PICS));
    expect(all(".media-row .bookmark-mark")).toHaveLength(0);
    await click($(".media-row .bookmark-btn"));
    expect(onBookmark.mock.calls).toEqual([
      ["r1", true, image("/tmp/a.png")],
      ["r1", true, image("/tmp/b.png")],
    ]);
    onBookmark.mockClear();
    shown = keeps("/tmp/a.png", "/tmp/b.png");
    await redraw(said(PICS));
    expect(all(".media-row > .bookmark-mark")).toHaveLength(1);
    await click($(".media-row .bookmark-btn"));
    expect(onBookmark.mock.calls.map((c) => c[1])).toEqual([false, false]);
  });

  it("adds only the missing ones to a partly kept group, which marks the kept picture", async () => {
    shown = keeps("/tmp/a.png");
    await draw(said(PICS));
    expect(all(".media-row > .bookmark-mark")).toHaveLength(0);
    expect(marked()).toEqual([true, false]);
    expect($(".media-row .bookmark-btn").dataset.on).toBeUndefined();
    await click($(".media-row .bookmark-btn"));
    expect(onBookmark.mock.calls).toEqual([["r1", true, image("/tmp/b.png")]]);
  });

  it("is taken of one picture from its right click menu, between the reply and the thumbs", async () => {
    await draw(said(PICS));
    await rightClick(all(".media-row img")[1]);
    expect(rows(".file-menu").slice(0, 5)).toEqual(["답장", "클립보드에 복사", "북마크에 넣기", "좋아요", "아쉬워요"]);
    await click(all(".file-menu .ctx button")[2]);
    expect(onBookmark.mock.calls).toEqual([["r1", true, image("/tmp/b.png")]]);
    shown = keeps("/tmp/b.png");
    await redraw(said(PICS));
    await rightClick(all(".media-row img")[1]);
    expect(rows(".file-menu")[2]).toBe("북마크에서 빼기");
    await rightClick(all(".media-row img")[0]);
    expect(rows(".file-menu")[2]).toBe("북마크에 넣기");
  });

  it("knows a name the message writes with escapes", async () => {
    const written = "![a](/tmp/my%20shot.png)";
    await draw(said(written));
    await click($(".media-row .bookmark-btn"));
    const sent = onBookmark.mock.lastCall![2];
    onBookmark.mockClear();
    // The daemon hands back the message's own spelling.
    shown = keeps("/tmp/my%20shot.png");
    await redraw(said(written));
    expect($(".media-row .bookmark-btn").dataset.on).toBe("true");
    expect(sent.path).toContain("my%20shot.png");
  });
});

describe("a reply to several pictures", () => {
  const group = pictureTarget(["/1.png", "/2.png", "/3.png", "/4.png", "/5.png", "/6.png"]);

  it("sends the bot every path, as picture quotes", () => {
    const sent = withReply("봐 줘", [group], null, false);
    expect(splitReplies(sent).replies.map((r) => r.snippet)).toEqual(group.refs);
    expect(splitReplies(sent).body).toBe("봐 줘");
  });

  it("does not quote the picture under the preview twice", () => {
    const sent = withReply("봐 줘", [group], { ref: "/2.png" }, false);
    expect(splitReplies(sent).replies).toHaveLength(6);
  });

  it("is one quote on the sent balloon", async () => {
    const { replies } = splitReplies(withReply("봐 줘", [group], null, false));
    expect(groupPictureReplies(replies)).toHaveLength(1);
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
    await act(async () => root.render(<ReplyQuotes replies={replies} agents={[]} whoOf={() => ""} />));
    expect(all(".reply-quote")).toHaveLength(1);
    expect($(".reply-quote").textContent).toBe("사진 6장");
  });
});

describe("marks on single pictures of a group", () => {
  const MANY = ["a", "b", "c", "d", "e", "f", "g"].map((n) => `![${n}](/tmp/${n}.png)`).join("\n");

  it("marks the +N cell for a picture folded under it", async () => {
    shown = keeps("/tmp/g.png");
    await draw(said(MANY));
    expect(marked()).toEqual([false, false, false, false, true]);
    expect(all(".media-row > .bookmark-mark")).toHaveLength(0);
  });

  it("is one mark on the group once every picture is kept", async () => {
    shown = keeps("/tmp/a.png", "/tmp/b.png");
    await draw(said(PICS));
    expect(all(".media-row > .bookmark-mark")).toHaveLength(1);
    expect(marked()).toEqual([false, false]);
  });

  it("moves the mark of the one picture pressed", async () => {
    await draw(said(PICS));
    await rightClick(all(".media-row img")[1]);
    await click(all(".file-menu .ctx button")[2]);
    shown = keeps("/tmp/b.png");
    await redraw(said(PICS));
    expect(all(".md-shot .bookmark-mark.bookmark-in")).toHaveLength(1);
    expect(marked()).toEqual([false, true]);
  });

  it("marks a picture that stands alone beside another", async () => {
    shown = keeps("/tmp/b.png");
    await draw(said("![a](/tmp/a.png)\n\n![b](/tmp/b.png)"));
    expect(all(".media-row .md-lone").map((cell) => !!cell.querySelector(".bookmark-mark"))).toEqual([false, true]);
  });
});

describe("copying a picture from its menu", () => {
  const item = () => all(".file-menu .ctx button").find((b) => b.textContent === "클립보드에 복사");

  it("copies the one pressed, under the reply, and says so", async () => {
    await draw(said(`설명\n\n${PICS}`));
    await rightClick(all(".media-row img")[1]);
    expect(rows(".file-menu").slice(0, 2)).toEqual(["답장", "클립보드에 복사"]);
    await click(item()!);
    expect(copyPicture.mock.calls).toEqual([["file:///tmp/b.png", 0]]);
    expect(notify).toHaveBeenCalledWith(expect.stringContaining("복사"), "ok");
  });

  it("says why when it could not", async () => {
    copyPicture.mockRejectedValue(new Error("no decoder"));
    await draw(said(PICS));
    await rightClick($(".media-row img"));
    await click(item()!);
    expect(notify).toHaveBeenCalledWith("하지 못했어요: no decoder", "error");
  });

  it("is not offered where no picture can be put on the clipboard", async () => {
    clipboard.can = false;
    await draw(said(PICS));
    await rightClick($(".media-row img"));
    expect(rows(".file-menu")).toContain("경로 복사");
    expect(item()).toBeUndefined();
  });

  it("leads the path copies outside the chat, and is not there for other files", async () => {
    await draw(said(PICS));
    const file = (path: string) => {
      const el = document.body.appendChild(document.createElement("div"));
      el.setAttribute("data-file", path);
      return el;
    };
    await rightClick(file("/tmp/list.png"));
    const names = rows(".file-menu");
    expect(names[names.indexOf("경로 복사") - 1]).toBe("클립보드에 복사");
    await click(item()!);
    expect(await copyPicture.mock.calls[0][0]).toBe("file:///tmp/list.png");
    for (const path of ["/tmp/notes.md", "/tmp/clip.mp4"]) {
      await rightClick(file(path));
      expect(rows(".file-menu")).toContain("경로 복사");
      expect(item()).toBeUndefined();
    }
  });
});
