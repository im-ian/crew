// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../LocaleContext";
import type { AgentInfo, BookmarkPart } from "../types";
import { BOOKMARK_MOVE_MS, BookmarkButton, BookmarkMark, BookmarkProvider } from "./Bookmarks";
import { BubbleMenu } from "./BubbleMenu";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root;
let host: HTMLDivElement;
let onSet: ReturnType<typeof vi.fn<(id: string, on: boolean) => void>>;
let reply: ReturnType<typeof vi.fn<() => void>>;

function Balloon({ marked }: { marked: string[] }) {
  return (
    <BookmarkProvider agent={{ id: "dev", bookmarks: marked } as AgentInfo} onSet={onSet}>
      <div className="bubble-row">
        <div className="bubble">
          words <a href="#x">link</a>
        </div>
        <BookmarkMark id="m1" />
        <div className="msg-actions">
          <button type="button" className="copy-btn">copy</button>
          <button type="button" className="copy-btn reply-btn" onClick={reply}>reply</button>
          <BookmarkButton id="m1" />
        </div>
      </div>
      <BubbleMenu />
    </BookmarkProvider>
  );
}

const show = (marked: string[] = []) => act(() => root.render(
  <LocaleProvider>
    <Balloon marked={marked} />
  </LocaleProvider>,
));
const $ = (selector: string) => document.querySelector<HTMLElement>(selector)!;
const rows = () => [...document.querySelectorAll<HTMLButtonElement>(".bubble-menu .ctx button")];
const labels = () => rows().map((b) => b.textContent);

function rightClick(on: Element, pointerType = "mouse") {
  const down = new MouseEvent("pointerdown", { bubbles: true, button: 2 });
  Object.defineProperty(down, "pointerType", { value: pointerType });
  const menu = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 10, clientY: 10 });
  act(() => {
    on.dispatchEvent(down);
    on.dispatchEvent(menu);
  });
  return menu.defaultPrevented;
}

beforeEach(() => {
  localStorage.setItem("crew.locale", "ko");
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  onSet = vi.fn();
  reply = vi.fn();
});
afterEach(() => {
  act(() => root.unmount());
  document.getSelection()?.removeAllRanges();
  document.body.innerHTML = "";
});

describe("bookmarks on a balloon", () => {
  it("marks a bookmarked message, and its button says which way it goes", () => {
    show();
    expect(document.querySelector(".bookmark-mark")).toBeNull();
    act(() => $(".bookmark-btn").click());
    expect(onSet).toHaveBeenLastCalledWith("m1", true, undefined);
    show(["m1"]);
    expect(document.querySelector(".bookmark-mark")).not.toBeNull();
    act(() => $(".bookmark-btn").click());
    expect(onSet).toHaveBeenLastCalledWith("m1", false, undefined);
  });

  it("opens reply, copy and bookmark on a right click", () => {
    show();
    expect(rightClick($(".bubble"))).toBe(true);
    expect(labels()).toHaveLength(3);
    act(() => rows()[0].click());
    expect(reply).toHaveBeenCalledOnce();
    expect(rows()).toHaveLength(0);
    rightClick($(".bubble"));
    act(() => rows()[2].click());
    expect(onSet).toHaveBeenLastCalledWith("m1", true, undefined);
  });

  it("adds the message's thumbs, from any of its balloons", () => {
    const up = vi.fn();
    const down = vi.fn();
    const thumbs = document.body.appendChild(document.createElement("div"));
    thumbs.innerHTML =
      '<div data-msg-id="m1"><div class="bubble-row"><div class="bubble">first</div><div class="msg-actions"><button class="copy-btn reply-btn">r</button></div></div>' +
      '<div class="bubble-row"><div class="bubble">last</div><div class="msg-actions"><button class="rate-btn" aria-label="좋아요" aria-pressed="true">u</button><button class="rate-btn" aria-label="아쉬워요" aria-pressed="false">d</button></div></div></div>';
    const [u, d] = thumbs.querySelectorAll(".rate-btn");
    u.addEventListener("click", up);
    d.addEventListener("click", down);
    show();
    rightClick(thumbs.querySelector(".bubble")!);
    expect(labels()).toEqual(["답장", "좋아요", "아쉬워요"]);
    expect(rows()[1].getAttribute("aria-pressed")).toBe("true");
    expect(rows()[2].getAttribute("aria-pressed")).toBe("false");
    act(() => rows()[2].click());
    expect(down).toHaveBeenCalledOnce();
    expect(up).not.toHaveBeenCalled();
  });

  it("hands the focus back when the menu key's menu is closed at once", async () => {
    show();
    const from = $(".reply-btn");
    from.focus();
    act(() => void from.dispatchEvent(new KeyboardEvent("keydown", { key: "ContextMenu", bubbles: true, cancelable: true })));
    await act(() => new Promise<void>((done) => requestAnimationFrame(() => done())));
    expect(document.activeElement).toBe(rows()[0]);
    act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })));
    expect(document.activeElement).toBe(from);
  });

  it("opens from the menu key on a balloon's button, and arrows walk it", () => {
    show();
    const from = $(".reply-btn");
    from.focus();
    const key = (name: string, shiftKey = false) => {
      const e = new KeyboardEvent("keydown", { key: name, shiftKey, bubbles: true, cancelable: true });
      act(() => void document.activeElement!.dispatchEvent(e));
      return e.defaultPrevented;
    };
    expect(key("F10", true)).toBe(true);
    expect(labels()).toHaveLength(3);
    key("ArrowDown");
    expect(document.activeElement).toBe(rows()[0]);
    key("ArrowUp");
    expect(document.activeElement).toBe(rows()[2]);
    key("Home");
    expect(document.activeElement).toBe(rows()[0]);
    key("Escape");
    expect(rows()).toHaveLength(0);
    expect(document.activeElement).toBe(from);
  });

  it("closes on Escape", () => {
    show(["m1"]);
    rightClick($(".bubble"));
    act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })));
    expect(rows()).toHaveLength(0);
  });

  it("leaves links, selected words and a finger's long press their own menu", () => {
    show();
    expect(rightClick($(".bubble a"))).toBe(false);
    expect(rightClick($(".bubble"), "touch")).toBe(false);
    document.getSelection()!.selectAllChildren($(".bubble"));
    expect(rightClick($(".bubble"))).toBe(false);
    expect(rows()).toHaveLength(0);
  });
});

describe("how a bookmark moves", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  const mark = () => document.querySelector<HTMLElement>(".bookmark-mark");
  const moving = () => [...document.querySelectorAll(".bookmark-in, .bookmark-out")].length;
  const press = () => act(() => $(".bookmark-btn").click());
  const wait = () => act(() => void vi.advanceTimersByTime(BOOKMARK_MOVE_MS));

  it("stays still for a chat opened or a change from another device", () => {
    show(["m1"]);
    expect(moving()).toBe(0);
    show([]);
    expect(mark()).toBeNull();
    show(["m1"]);
    expect(moving()).toBe(0);
  });

  it("pops the mark and the button the user pressed, once", () => {
    show();
    press();
    show(["m1"]);
    expect(mark()!.classList.contains("bookmark-in")).toBe(true);
    expect($(".bookmark-btn").classList.contains("bookmark-in")).toBe(true);
    expect(mark()!.classList.contains("is-late")).toBe(false);
    wait();
    expect(mark()).not.toBeNull();
    expect(moving()).toBe(0);
  });

  it("holds the mark back while a swiped balloon swings home", () => {
    show();
    $(".bookmark-btn").dataset.swiped = "";
    press();
    show(["m1"]);
    expect(mark()!.classList.contains("is-late")).toBe(true);
    expect($(".bookmark-btn").dataset.swiped).toBeUndefined();
  });

  it("drains a mark the user takes off, then removes it", () => {
    show(["m1"]);
    press();
    show([]);
    expect(mark()!.classList.contains("bookmark-out")).toBe(true);
    expect(mark()!.getAttribute("aria-hidden")).toBe("true");
    wait();
    expect(mark()).toBeNull();
    show(["m1"]);
    expect(moving()).toBe(0);
  });

  it("does not pop again when a save is refused", () => {
    show();
    press();
    show(["m1"]);
    show([]);
    expect(mark()).toBeNull();
    expect(moving()).toBe(0);
    wait();
    show(["m1"]);
    press();
    show([]);
    show(["m1"]);
    expect(mark()).not.toBeNull();
    expect(moving()).toBe(0);
  });
});

describe("the words, the card and a picture of one message", () => {
  const card: BookmarkPart = { kind: "card" };
  const picture: BookmarkPart = { kind: "image", path: "/tmp/한 글 1.png" };
  const parts = [["words", undefined], ["card", card], ["picture", picture]] as const;

  const draw = (on: readonly (BookmarkPart | undefined)[]) =>
    act(() =>
      root.render(
        <LocaleProvider>
          <BookmarkProvider
            agent={{
              id: "dev",
              bookmarks: on.includes(undefined) ? ["m1"] : [],
              bookmarked_parts: on.filter((p): p is BookmarkPart => !!p).map((part) => ({ id: "m1", part })),
            } as unknown as AgentInfo}
            onSet={onSet}
          >
            {parts.map(([name, part]) => (
              <div key={name} data-part={name}>
                <BookmarkMark id="m1" part={part} />
                <BookmarkButton id="m1" part={part} />
              </div>
            ))}
          </BookmarkProvider>
        </LocaleProvider>,
      ),
    );

  it.each(parts)("pressing the %s moves and marks that one alone", (name, part) => {
    draw([]);
    act(() => $(`[data-part="${name}"] .bookmark-btn`).click());
    expect(onSet).toHaveBeenLastCalledWith("m1", true, part);
    draw([part]);
    for (const [other] of parts) {
      const moved = document.querySelectorAll(`[data-part="${other}"] .bookmark-in`).length;
      const marks = document.querySelectorAll(`[data-part="${other}"] .bookmark-mark`).length;
      expect([other, moved, marks]).toEqual(other === name ? [other, 2, 1] : [other, 0, 0]);
    }
  });
});
