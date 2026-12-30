// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../LocaleContext";
import { BookmarkButton, BookmarkMark, BookmarkProvider } from "./Bookmarks";
import { BubbleMenu } from "./BubbleMenu";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root;
let host: HTMLDivElement;
let onSet: ReturnType<typeof vi.fn<(id: string, on: boolean) => void>>;
let reply: ReturnType<typeof vi.fn<() => void>>;

function Balloon({ marked }: { marked: string[] }) {
  return (
    <BookmarkProvider ids={marked} onSet={onSet}>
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
    expect(onSet).toHaveBeenLastCalledWith("m1", true);
    show(["m1"]);
    expect(document.querySelector(".bookmark-mark")).not.toBeNull();
    act(() => $(".bookmark-btn").click());
    expect(onSet).toHaveBeenLastCalledWith("m1", false);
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
    expect(onSet).toHaveBeenLastCalledWith("m1", true);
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
