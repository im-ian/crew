/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo } from "../types";
import { Composer } from "./Composer";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function device(phone: boolean) {
  window.matchMedia = ((q: string) => ({
    matches: q.includes("hover: none") || q.includes("max-width") ? phone : false,
    media: q,
    addEventListener() {},
    removeEventListener() {},
  })) as never;
}

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

beforeEach(() => {
  vi.stubGlobal("requestAnimationFrame", (fn: FrameRequestCallback) => {
    fn(0);
    return 0;
  });
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
});

const bots = [{ id: "a", name: "개발자", status: "working", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo];

/** The empty box, with lines waiting, and what Enter asks of the app. */
function composer(over: { pick?: string | null; text?: string; onSend?: () => Promise<boolean> } = {}) {
  const onWaitingEnter = vi.fn((_pick: string | null) => true);
  const onSend = vi.fn(over.onSend ?? (async () => true));
  mount(
    <Composer
      agents={bots}
      selected="a"
      selectedKind="agent"
      placeholder="메시지"
      onSend={onSend}
      waitingIds={["w1", "w2"]}
      queuePick={over.pick ?? null}
      onWaitingEnter={onWaitingEnter}
    />,
  );
  const box = document.querySelector<HTMLElement>(".composer-input")!;
  if (over.text) {
    act(() => {
      box.textContent = over.text!;
      box.dispatchEvent(new Event("input", { bubbles: true }));
    });
  }
  return { box, onWaitingEnter, onSend };
}

function enter(box: HTMLElement, init: KeyboardEventInit = {}) {
  const ev = new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true, ...init });
  act(() => void box.dispatchEvent(ev));
  return ev;
}

describe("Enter in an empty box while lines wait", () => {
  beforeEach(() => device(false));

  it("asks the app, with nothing picked, and spends the key", () => {
    const { box, onWaitingEnter } = composer();
    const ev = enter(box);
    expect(onWaitingEnter).toHaveBeenCalledWith(null);
    expect(ev.defaultPrevented).toBe(true);
  });

  it("asks the app with the picked line", () => {
    const { box, onWaitingEnter } = composer({ pick: "w2" });
    expect(enter(box).defaultPrevented).toBe(true);
    expect(onWaitingEnter).toHaveBeenCalledWith("w2");
  });

  it("goes on as it did when the app has nothing to do with it", () => {
    const { box, onWaitingEnter } = composer();
    onWaitingEnter.mockReturnValue(false);
    expect(enter(box).defaultPrevented).toBe(true);
    expect(onWaitingEnter).toHaveBeenCalledTimes(1);
  });

  it("does not ask when there is text, so that text is what goes", () => {
    const { box, onWaitingEnter, onSend } = composer({ text: "먼저 이거" });
    enter(box);
    expect(onWaitingEnter).not.toHaveBeenCalled();
    expect(onSend).toHaveBeenCalledTimes(1);
  });

  it.each([["shiftKey"], ["metaKey"], ["ctrlKey"], ["altKey"]])("does not ask on %s with Enter", (mod) => {
    const { box, onWaitingEnter } = composer();
    enter(box, { [mod]: true });
    expect(onWaitingEnter).not.toHaveBeenCalled();
  });

  it("leaves the key to the IME while a word is being composed", () => {
    const { box, onWaitingEnter } = composer();
    const ev = new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true, isComposing: true });
    act(() => void box.dispatchEvent(ev));
    expect(onWaitingEnter).not.toHaveBeenCalled();
  });
});

describe("Enter on a phone", () => {
  beforeEach(() => device(true));

  it("keeps breaking the line when nothing is picked", () => {
    const { box, onWaitingEnter } = composer();
    enter(box);
    expect(onWaitingEnter).not.toHaveBeenCalled();
  });
});

describe("a send while the bot compacts", () => {
  it.each([
    [true, false],
    [false, "in-order"],
  ])("compacting=%s steers=%s", async (compacting, steers) => {
    const onSend = vi.fn(async () => true);
    mount(
      <Composer
        agents={bots}
        selected="a"
        selectedKind="agent"
        placeholder="메시지"
        onSend={onSend}
        canSteer
        compacting={compacting}
      />,
    );
    const box = host!.querySelector<HTMLDivElement>('[contenteditable="true"]')!;
    box.textContent = "이것도 봐 줘";
    await act(async () => {
      box.dispatchEvent(new Event("input", { bubbles: true }));
      host!.querySelector("form")!.requestSubmit();
    });
    expect(onSend).toHaveBeenCalledWith("이것도 봐 줘", steers);
  });
});

describe("a send while a subagent runs", () => {
  it("waits its turn", async () => {
    const onSend = vi.fn(async () => true);
    mount(<Composer agents={bots} selected="a" selectedKind="agent" placeholder="메시지" onSend={onSend} canSteer delegating />);
    const box = host!.querySelector<HTMLDivElement>('[contenteditable="true"]')!;
    box.textContent = "이것도 봐 줘";
    await act(async () => {
      box.dispatchEvent(new Event("input", { bubbles: true }));
      host!.querySelector("form")!.requestSubmit();
    });
    expect(onSend).toHaveBeenCalledWith("이것도 봐 줘", false);
  });
});
