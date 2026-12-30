/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { installTapActions } from "../mobile";
import type { AgentInfo, BookmarkPart, ChatMessage } from "../types";
import { BubbleMenu } from "./BubbleMenu";
import { ChatThread } from "./ChatThread";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
window.matchMedia = ((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} })) as never;

let root: Root;
let host: HTMLDivElement;
const onBookmark = vi.fn<(id: string, on: boolean, part?: BookmarkPart) => void>();
const scrolled = vi.fn();
beforeEach(() => {
  onBookmark.mockClear();
  scrolled.mockClear();
  Element.prototype.scrollIntoView = function () {
    scrolled(this.className);
  };
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
});

const PIC = "![a](https://example.com/a.png)";
const PIC2 = "![b](https://example.com/b.png)";
const question = (state: "pending" | "answered" | "closed") =>
  ({
    id: "c1",
    state,
    title: "배포",
    questions: [{ question: "지금 할까요?", options: [{ label: "네" }, { label: "아니요" }] }],
  }) as unknown as ChatMessage["choice"];
const msg = (extra: Partial<ChatMessage>): ChatMessage => ({ id: "r1", role: "assistant", from: "a", ts: 3, text: "", ...extra });

// The same array per message, as a thread with no new line has.
const threads = new WeakMap<ChatMessage, ChatMessage[]>();
function draw(message: ChatMessage, marks: Partial<AgentInfo> = {}, jump?: BookmarkPart, done?: () => void) {
  const bot = { id: "a", name: "개발자", cli: "claude", status: "idle", cmd: [], cwd: "", routines: [], ...marks } as unknown as AgentInfo;
  const thread = threads.get(message) ?? [message];
  threads.set(message, thread);
  act(() =>
    root.render(
      <>
        <ChatThread
          messages={thread}
          agents={[bot]}
          selected="a"
          selectedKind="agent"
          currentAgent={bot}
          stick={false}
          onStick={() => {}}
          onReply={() => {}}
          onAnswerChoice={() => {}}
          onApprove={() => {}}
          onBookmark={onBookmark}
          highlightId={jump ? message.id : null}
          highlightPart={jump}
          onHighlightDone={done}
        />
        <BubbleMenu />
      </>,
    ),
  );
}

const $ = (selector: string) => document.querySelector<HTMLElement>(selector)!;
const items = () => [...document.querySelectorAll<HTMLButtonElement>(".bubble-menu .ctx button")];
function rightClick(on: Element) {
  const menu = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 10, clientY: 10 });
  act(() => void on.dispatchEvent(menu));
  return menu.defaultPrevented;
}
const card = { kind: "card" } as const;

describe("a bookmark on a card", () => {
  it.each(["pending", "answered", "closed"] as const)("is put on a %s card from the right click menu", (state) => {
    draw(msg({ choice: question(state) }));
    expect(rightClick($(".card-row .choice-card"))).toBe(true);
    expect(items().map((b) => b.textContent)).toEqual(["북마크에 넣기"]);
    act(() => items()[0].click());
    expect(onBookmark).toHaveBeenLastCalledWith("r1", true, card);
  });

  it("marks the card, not the words above it, and takes it off again", () => {
    draw(msg({ text: "설명", choice: question("answered") }), { bookmarked_parts: [{ id: "r1", part: card }] });
    expect(document.querySelectorAll(".bookmark-mark")).toHaveLength(1);
    expect($(".bookmark-mark").parentElement!.className).toBe("card-row");
    rightClick($(".card-row .choice-card"));
    act(() => items()[0].click());
    expect(onBookmark).toHaveBeenLastCalledWith("r1", false, card);
  });

  it("is in an open card's ⋯ menu", () => {
    draw(msg({ choice: question("pending") }));
    act(() => $(".choice-more").click());
    const item = [...document.querySelectorAll<HTMLButtonElement>(".snooze-row")].find((b) => b.textContent === "북마크에 넣기")!;
    act(() => item.click());
    expect(onBookmark).toHaveBeenLastCalledWith("r1", true, card);
  });

  it("is on a permission card too", () => {
    draw(msg({ text: "파일을 지울게요.", approval: "allowed" }));
    rightClick($(".approval-status"));
    act(() => items()[0].click());
    expect(onBookmark).toHaveBeenLastCalledWith("r1", true, card);
  });

  it("shows its button under a tapped card on a touch screen", () => {
    const off = installTapActions();
    draw(msg({ choice: question("answered") }));
    act(() => $(".card-row .choice-card").click());
    expect($(".card-row").classList.contains("show-actions")).toBe(true);
    expect($(".card-row > .msg-actions time.msg-time")).not.toBeNull();
    act(() => $(".card-row > .msg-actions .bookmark-btn").click());
    expect(onBookmark).toHaveBeenLastCalledWith("r1", true, card);
    off();
  });

  it("is where a jump to the card goes and flashes", () => {
    draw(msg({ text: "긴 설명", choice: question("answered") }), {}, card);
    expect(scrolled).toHaveBeenLastCalledWith(expect.stringContaining("card-row"));
    expect($(".card-row").classList.contains("flash")).toBe(true);
    expect($(".row").classList.contains("flash")).toBe(false);
  });
});

describe("a bookmarked picture", () => {
  const words = `처음\n\n${PIC}\n\n가운데\n\n${PIC2}`;
  const part = { kind: "image", path: "https://example.com/b.png" } as const;

  it("marks the group that holds it, and no other", () => {
    draw(msg({ text: words }), { bookmarked_parts: [{ id: "r1", part }] });
    const marks = [...document.querySelectorAll(".bookmark-mark")];
    expect(marks).toHaveLength(1);
    expect(marks[0].parentElement!.querySelector("img")!.getAttribute("alt")).toBe("b");
  });

  it("is where a jump to it goes", () => {
    draw(msg({ text: words }), {}, part);
    const cells = [...document.querySelectorAll(".flash")];
    expect(cells).toHaveLength(1);
    expect(cells[0].querySelector("img")!.getAttribute("alt")).toBe("b");
  });
});

describe("a picture among others", () => {
  const urls = ["a", "b", "c", "d", "e", "f"].map((n) => `![${n}](https://example.com/${n}.png)`);
  const jump = (path: string) => {
    draw(msg({ text: urls.join("\n") }), {}, { kind: "image", path });
    return [...document.querySelectorAll(".flash")].map((cell) => cell.querySelector("img")!.getAttribute("alt"));
  };

  it("flashes alone on a jump", () => {
    expect(jump("https://example.com/b.png")).toEqual(["b"]);
  });

  it("flashes the +N cell when it is folded into it", () => {
    const flashed = jump("https://example.com/f.png");
    expect(flashed).toHaveLength(1);
    expect(document.querySelectorAll(".flash .md-gallery-more")).toHaveLength(1);
  });
});

describe("a message that is only a file", () => {
  it("can be bookmarked", () => {
    draw(msg({ text: "[notes.txt](/tmp/notes.txt)" }));
    act(() => $(".bubble-row .bookmark-btn").click());
    expect(onBookmark).toHaveBeenLastCalledWith("r1", true, undefined);
  });
});

describe("a jump's flash", () => {
  it("is timed anew when it moves to another part of the same message", () => {
    vi.useFakeTimers();
    const done = vi.fn();
    const message = msg({ text: `${PIC}\n\n그리고\n\n${PIC2}` });
    const to = (name: string) => ({ kind: "image", path: `https://example.com/${name}.png` }) as BookmarkPart;
    draw(message, {}, to("a"), done);
    act(() => vi.advanceTimersByTime(1000));
    draw(message, {}, to("b"), done);
    act(() => vi.advanceTimersByTime(1000));
    expect(done).not.toHaveBeenCalled();
    act(() => vi.advanceTimersByTime(600));
    expect(done).toHaveBeenCalledOnce();
    vi.useRealTimers();
  });

  it("scrolls to the other part of the same message, also after the reader moved", () => {
    const seen: string[] = [];
    const was = Element.prototype.scrollIntoView;
    Element.prototype.scrollIntoView = function (this: Element) {
      seen.push(this.getAttribute("data-shot") ?? this.className);
    };
    const message = msg({ text: `${PIC}\n\n그리고\n\n${PIC2}` });
    const to = (name: string) => ({ kind: "image", path: `https://example.com/${name}.png` }) as BookmarkPart;
    const last = () => seen[seen.length - 1];
    draw(message, {}, to("a"));
    expect(last()).toContain("a.png");
    draw(message, {}, to("b"));
    expect(last()).toContain("b.png");

    // The reader's own scroll ends the pull; drawing the same jump again stays put.
    act(() => void host.querySelector("[data-msg-id]")!.dispatchEvent(new WheelEvent("wheel", { bubbles: true })));
    const count = seen.length;
    draw(message, {}, to("b"));
    expect(seen).toHaveLength(count);
    threads.set(message, [message, msg({ id: "r2", text: "새 줄" })]);
    draw(message, {}, to("b"));
    expect(seen).toHaveLength(count);
    // A new jump is asked for, so it goes there.
    draw(message, {}, to("a"));
    expect(last()).toContain("a.png");
    // Also back to the one the reader had scrolled away from.
    act(() => void host.querySelector("[data-msg-id]")!.dispatchEvent(new WheelEvent("wheel", { bubbles: true })));
    draw(message, {}, to("b"));
    draw(message, {}, to("a"));
    expect(last()).toContain("a.png");
    Element.prototype.scrollIntoView = was;
  });
});
