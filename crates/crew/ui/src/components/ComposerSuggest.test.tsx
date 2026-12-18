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

const bots = [{ id: "a", name: "개발자", status: "idle", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo];

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

function composer(extra: { suggest?: string | null; busy?: boolean } = {}) {
  const onSend = vi.fn(async () => true);
  mount(
    <Composer
      agents={bots}
      selected="a"
      selectedKind="agent"
      placeholder="메시지"
      onSend={onSend}
      suggest={extra.suggest === undefined ? "머지해줘" : extra.suggest}
      busy={extra.busy}
    />,
  );
  return { box: document.querySelector<HTMLElement>(".composer-input")!, onSend };
}

function type(box: HTMLElement, text: string) {
  act(() => {
    box.textContent = text;
    box.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

function key(box: HTMLElement, k: string) {
  const ev = new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true });
  act(() => {
    box.dispatchEvent(ev);
  });
  return ev;
}

describe("the next-message suggestion on a computer", () => {
  beforeEach(() => device(false));

  it("shows faintly in the empty box with a Tab hint", () => {
    const { box } = composer();
    expect(box.getAttribute("data-placeholder")).toBe("머지해줘");
    expect(document.querySelector(".suggest-key")?.textContent).toBe("Tab");
    expect(document.querySelector(".suggest-chip")).toBeNull();
  });

  it("is filled by Tab and not sent", () => {
    const { box, onSend } = composer();
    const ev = key(box, "Tab");
    expect(ev.defaultPrevented).toBe(true);
    expect(box.textContent).toBe("머지해줘");
    expect(onSend).not.toHaveBeenCalled();
    expect(document.querySelector(".suggest-key")).toBeNull();
  });

  it("is hidden by Esc, and Tab then does nothing of its own", () => {
    const { box } = composer();
    expect(key(box, "Escape").defaultPrevented).toBe(true);
    expect(box.getAttribute("data-placeholder")).toBe("메시지");
    expect(key(box, "Tab").defaultPrevented).toBe(false);
  });

  it("goes on after what is typed while it starts the same, and goes away when not", () => {
    const { box } = composer();
    type(box, "머");
    expect(box.classList.contains("has-ghost")).toBe(true);
    expect(box.getAttribute("data-ghost")).toBe("지해줘");
    expect(key(box, "Tab").defaultPrevented).toBe(true);
    expect(box.textContent).toBe("머지해줘");
    type(box, "배");
    expect(box.classList.contains("has-ghost")).toBe(false);
    expect(key(box, "Tab").defaultPrevented).toBe(false);
  });

  it("is not offered while the bot works or when there is none", () => {
    const busy = composer({ busy: true });
    expect(busy.box.getAttribute("data-placeholder")).not.toBe("머지해줘");
    expect(document.querySelector(".suggest-key")).toBeNull();
    act(() => root?.unmount());
    host?.remove();
    const none = composer({ suggest: null });
    expect(none.box.getAttribute("data-placeholder")).toBe("메시지");
    expect(document.querySelector(".suggest-key")).toBeNull();
  });
});

describe("the next-message suggestion on a phone", () => {
  beforeEach(() => device(true));

  it("is one chip that fills the box and sends nothing", () => {
    const { box, onSend } = composer();
    const chip = document.querySelector<HTMLButtonElement>(".suggest-chip")!;
    expect(chip.textContent).toBe("머지해줘");
    expect(box.getAttribute("data-placeholder")).toBe("메시지");
    act(() => chip.click());
    expect(box.textContent).toBe("머지해줘");
    expect(onSend).not.toHaveBeenCalled();
    expect(document.querySelector(".suggest-chip")).toBeNull();
  });

  it("keeps only the part still to type once typing starts the same way", () => {
    const { box } = composer();
    type(box, "머");
    expect(document.querySelector(".suggest-chip b")?.textContent).toBe("머");
    type(box, "배");
    expect(document.querySelector(".suggest-chip")).toBeNull();
  });
});
