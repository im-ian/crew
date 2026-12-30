/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, ChatMessage } from "../types";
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
const scrolled = vi.fn();
const done = vi.fn();
beforeEach(() => {
  vi.useFakeTimers();
  scrolled.mockClear();
  done.mockClear();
  Element.prototype.scrollIntoView = function () {
    scrolled(this.getAttribute("data-msg-id"));
  };
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
  vi.useRealTimers();
});

const bot = { id: "a", name: "개발자", cli: "claude", status: "idle", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo;
const line = (id: string): ChatMessage => ({ id, role: "assistant", from: "a", ts: 3, text: id });
const later = () => act(() => void vi.advanceTimersByTime(2000));

function draw(ids: string[], highlightId: string | null) {
  act(() =>
    root.render(
      <ChatThread
        messages={ids.map(line)}
        agents={[bot]}
        selected="a"
        selectedKind="agent"
        currentAgent={bot}
        stick={false}
        onStick={() => {}}
        highlightId={highlightId}
        onHighlightDone={done}
      />,
    ),
  );
}

const thread = () => host.querySelector<HTMLElement>(".thread")!;
const input = (event: Event) => act(() => void thread().dispatchEvent(event));

describe("a jump to a line", () => {
  it("waits however long the line takes, then scrolls to it and times the flash from there", () => {
    draw(["b"], "a1");
    later();
    later();
    expect(done).not.toHaveBeenCalled();
    draw(["a1", "b"], "a1");
    expect(scrolled).toHaveBeenLastCalledWith("a1");
    later();
    expect(done).toHaveBeenCalledTimes(1);
  });

  it("is given up when the reader scrolls before the line is there", () => {
    draw(["b"], "a1");
    input(new WheelEvent("wheel", { bubbles: true }));
    expect(done).toHaveBeenCalledTimes(1);
    draw(["a1", "b"], "a1");
    expect(scrolled).not.toHaveBeenCalledWith("a1");
  });

  it("stays on through a press or a letter typed in the thread", () => {
    draw(["b"], "a1");
    input(new KeyboardEvent("keydown", { key: "a", bubbles: true }));
    act(() => void host.querySelector(".bubble")!.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true })));
    expect(done).not.toHaveBeenCalled();
    input(new KeyboardEvent("keydown", { key: "PageUp", bubbles: true }));
    expect(done).toHaveBeenCalledTimes(1);
  });

  it("does not pull the reader back once they move off it", () => {
    draw(["a1", "b"], "a1");
    scrolled.mockClear();
    input(new WheelEvent("wheel", { bubbles: true }));
    expect(done).not.toHaveBeenCalled();
    draw(["a1", "b", "c"], "a1");
    expect(scrolled).not.toHaveBeenCalledWith("a1");
  });
});
