/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo } from "../types";
import { Composer } from "./Composer";
import { MentionField } from "./MentionField";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

/** A phone: the narrow layout, worked by finger. Or a desktop window. */
function device(phone: boolean, { narrow = phone, touch = phone } = {}) {
  window.matchMedia = ((q: string) => ({
    matches: q.includes("hover: none") && !q.includes("max-width") ? touch : narrow,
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

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
});

function enter(el: Element, over: KeyboardEventInit = {}): KeyboardEvent {
  const ev = new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true, ...over });
  act(() => {
    el.dispatchEvent(ev);
  });
  return ev;
}

const bots = [{ id: "a", name: "개발자", status: "idle", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo];

function composer(onSend = vi.fn(async () => true)) {
  mount(<Composer agents={bots} selected="a" selectedKind="agent" placeholder="메시지" onSend={onSend} />);
  const box = document.querySelector<HTMLElement>(".composer-input")!;
  act(() => {
    box.textContent = "안녕";
    box.dispatchEvent(new Event("input", { bubbles: true }));
  });
  return { box, onSend };
}

describe("return on a phone", () => {
  it("breaks the line in the composer: the editor does it, and nothing is sent", async () => {
    device(true);
    const { box, onSend } = composer();
    const ev = enter(box);
    expect(ev.defaultPrevented).toBe(false);
    expect(enter(box, { shiftKey: true }).defaultPrevented).toBe(false);
    await act(async () => {});
    expect(onSend).not.toHaveBeenCalled();
    expect(box.getAttribute("enterkeyhint")).toBe("enter");
  });

  it("still sends from the send button", async () => {
    device(true);
    const { onSend } = composer();
    await act(async () => {
      document.querySelector<HTMLButtonElement>("button[type='submit']")!.click();
    });
    expect(onSend).toHaveBeenCalledWith("안녕", false);
  });

  it("keeps ⌘Enter from a keyboard plugged into the phone", async () => {
    device(true);
    const { box, onSend } = composer();
    expect(enter(box, { metaKey: true }).defaultPrevented).toBe(true);
    await act(async () => {});
    expect(onSend).toHaveBeenCalled();
  });

  it("breaks the line in a question card's typed answer instead of going on", () => {
    device(true);
    const onEnter = vi.fn();
    mount(<MentionField className="textin" value="" disabled={false} agents={bots} onChange={() => {}} onEnter={onEnter} />);
    const field = document.querySelector<HTMLElement>(".mention-field")!;
    expect(enter(field).defaultPrevented).toBe(false);
    expect(onEnter).not.toHaveBeenCalled();
    expect(field.getAttribute("enterkeyhint")).toBe("enter");
  });
});

describe("Enter on a desktop", () => {
  it("sends from the composer, and ⇧Enter breaks the line", async () => {
    device(false);
    const { box, onSend } = composer();
    expect(box.getAttribute("enterkeyhint")).toBe("send");
    expect(enter(box, { shiftKey: true }).defaultPrevented).toBe(true);
    await act(async () => {});
    expect(onSend).not.toHaveBeenCalled();
    expect(enter(box).defaultPrevented).toBe(true);
    await act(async () => {});
    expect(onSend).toHaveBeenCalled();
  });

  it("sends at once on ⌘Enter too: an open question does not hold it", async () => {
    device(false);
    const { box, onSend } = composer();
    enter(box, { metaKey: true });
    await act(async () => {});
    expect(onSend.mock.calls).toEqual([["안녕", false]]);
    expect(document.querySelector("[role='dialog']")).toBeNull();
  });

  it("goes on from a card's typed answer", () => {
    device(false);
    const onEnter = vi.fn();
    mount(<MentionField className="textin" value="" disabled={false} agents={bots} onChange={() => {}} onEnter={onEnter} />);
    enter(document.querySelector(".mention-field")!);
    expect(onEnter).toHaveBeenCalledTimes(1);
  });

  it("keeps sending in a narrow desktop window, and on a tablet with room", async () => {
    device(false, { narrow: true, touch: false });
    let { box, onSend } = composer();
    enter(box);
    await act(async () => {});
    expect(onSend).toHaveBeenCalled();
    act(() => root?.unmount());
    device(false, { narrow: false, touch: true });
    ({ box, onSend } = composer());
    enter(box);
    await act(async () => {});
    expect(onSend).toHaveBeenCalled();
  });
});
