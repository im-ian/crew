/**
 * @vitest-environment happy-dom
 */
import { act, useRef, type RefObject } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useReseat, useStick } from "./components/ChatThread";
import { afterOlder } from "./usePaneMessages";
import type { ChatMessage } from "./types";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// Ten lines in a 500px thread. At 800 wide each is 100 tall; at 400 they wrap
// to 200.
let width = 800;
// Lines removed from the top.
let gone = 0;
const lineHeight = () => (width === 800 ? 100 : 200);
const VIEW = 500;

let root: Root | undefined;
let host: HTMLDivElement;
let follows: boolean[] = [];

type Api = ReturnType<typeof useStick>;
let thread: RefObject<HTMLDivElement | null>;
let stick: Api;

function Thread() {
  const ref = useRef<HTMLDivElement>(null);
  thread = ref;
  stick = useStick(ref, (at) => follows.push(at));
  return (
    <div ref={ref} className="thread">
      {Array.from({ length: 10 }, (_, i) => <p key={i} data-msg-id={`m${i}`} />)}
    </div>
  );
}

const rect = (top: number, height: number) => ({ top, height, bottom: top + height, left: 0, right: width, width, x: 0, y: top }) as DOMRect;

beforeEach(() => {
  width = 800;
  gone = 0;
  follows = [];
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    const id = this.getAttribute("data-msg-id");
    if (id === null) return rect(0, VIEW);
    return rect((Number(id.slice(1)) - gone) * lineHeight() - (this.parentElement?.scrollTop ?? 0), lineHeight());
  });
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root!.render(<Thread />));
  const el = thread.current!;
  Object.defineProperty(el, "clientWidth", { get: () => width });
  Object.defineProperty(el, "clientHeight", { get: () => VIEW });
  Object.defineProperty(el, "scrollHeight", { get: () => 10 * lineHeight() });
});

afterEach(() => {
  act(() => root?.unmount());
  host.remove();
  vi.restoreAllMocks();
});

/** The reader scrolls there. */
const scroll = (top: number) => act(() => {
  thread.current!.scrollTop = top;
  stick.sync();
});

describe("a reader part way up", () => {
  it("stays on their line when the thread narrows and widens again", () => {
    // Line 3 with half of it past the top.
    scroll(350);
    width = 400;
    act(() => void stick.sync());
    expect(thread.current!.scrollTop).toBe(700);
    width = 800;
    act(() => void stick.sync());
    expect(thread.current!.scrollTop).toBe(350);
  });

  it("goes back to the line, not the pixel, when the box around the thread is rebuilt", () => {
    scroll(350);
    width = 400;
    // WebKit drops the scroll as it rebuilds.
    thread.current!.scrollTop = 0;
    act(() => stick.restore(false));
    expect(thread.current!.scrollTop).toBe(700);
    expect(stick.held()).toBe("m3");
    // The reader moves on: that line no longer holds the thread.
    scroll(900);
    expect(stick.held()).toBeNull();
  });

  it("is not read as moving by a change of width", () => {
    scroll(350);
    follows = [];
    width = 400;
    act(() => void stick.sync());
    expect(follows).toEqual([]);
  });

  it("follows the end after scrolling back down, whatever the width", () => {
    scroll(350);
    scroll(500);
    width = 400;
    thread.current!.scrollTop = 0;
    act(() => stick.restore(true));
    expect(thread.current!.scrollTop).toBe(2000);
  });
});

describe("lines removed from the top", () => {
  /** The first `count` lines leave the thread. */
  const remove = (count: number) => {
    gone = count;
    for (let i = 0; i < count; i++) thread.current!.querySelector(`[data-msg-id="m${i}"]`)!.remove();
  };

  it("leaves a reader part way up on their line", () => {
    scroll(350);
    remove(2);
    act(() => stick.reseat());
    expect(thread.current!.scrollTop).toBe(150);
  });

  it("shows the oldest line left when the reader's went too", () => {
    scroll(350);
    remove(5);
    act(() => stick.reseat());
    expect(thread.current!.scrollTop).toBe(0);
  });

  it("moves nothing for a reader at the end", () => {
    scroll(500);
    remove(2);
    act(() => stick.reseat());
    expect(thread.current!.scrollTop).toBe(500);
  });

  it("is noticed only where some of the same chat's lines stayed", () => {
    const reseat = vi.fn();
    const lines = (...ids: string[]) => ids.map((id) => ({ id }));
    function Watch({ chat, rows }: { chat: string; rows: { id: string }[] }) {
      useReseat(chat, rows, reseat);
      return null;
    }
    const box = createRoot(document.createElement("div"));
    const draw = (chat: string, rows: { id: string }[]) => act(() => box.render(<Watch chat={chat} rows={rows} />));
    draw("a", lines("1", "2"));
    draw("a", lines("1", "2", "3"));
    expect(reseat).not.toHaveBeenCalled();
    draw("a", lines("2", "3"));
    expect(reseat).toHaveBeenCalledTimes(1);
    // Another chat, under its own name or still under this one.
    draw("b", lines("2"));
    draw("b", lines("x", "y"));
    expect(reseat).toHaveBeenCalledTimes(1);
    act(() => box.unmount());
  });
});

describe("afterOlder", () => {
  const rows = (...ids: string[]) => ids.map((id) => ({ id }) as ChatMessage);
  const ids = (list: ChatMessage[]) => list.map((m) => m.id);

  it("keeps the older rows held in front of the newest page", () => {
    expect(ids(afterOlder(rows("a", "b", "c"), rows("b", "c", "d")))).toEqual(["a", "b", "c", "d"]);
  });

  it("drops held rows the retention setting removed, but not what it keeps", () => {
    const day = 1_800_000_000_000;
    const at = (id: string, ts: number, extra: Partial<ChatMessage> = {}) => ({ id, ts, ...extra }) as ChatMessage;
    const card = (delivery: "held" | "queued" | "read") => ({ choice: { state: "answered", delivery } }) as Partial<ChatMessage>;
    const held = [
      at("a", day + 1),
      at("no-time", 0),
      at("ask", day + 2, { approval: "pending" }),
      at("unsent", day + 2, { queued: true }),
      at("held", day + 3, card("held")),
      at("queued", day + 3, card("queued")),
      at("read", day + 3, card("read")),
      at("b", day + 10),
      at("c", day + 20),
    ];
    expect(ids(afterOlder(held, [at("c", day + 20), at("d", day + 30)], day + 5))).toEqual(["no-time", "ask", "unsent", "held", "queued", "b", "c", "d"]);
  });

  it("takes the page alone when it does not start inside what is held", () => {
    expect(ids(afterOlder(rows("a", "b"), rows("x", "y")))).toEqual(["x", "y"]);
    expect(ids(afterOlder(rows("a", "b"), []))).toEqual([]);
  });
});
