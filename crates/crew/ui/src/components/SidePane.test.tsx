/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { PaneWidthContext, type PaneWidth } from "../paneWidth";
import { SidePane } from "./SidePane";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLElement | undefined;

beforeEach(() => {
  // The chat column is 1200px wide, so a panel may be widened to 840.
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 1200 });
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
});

function mount(node: ReactNode) {
  host = document.createElement("main");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

function pane(kept: PaneWidth | null, children: ReactNode = <SidePane labelledBy="x" focusKey="k">body</SidePane>) {
  return <PaneWidthContext.Provider value={kept}>{children}</PaneWidthContext.Provider>;
}

const peekW = () => host?.style.getPropertyValue("--peek-w");

function press(key: string) {
  act(() => {
    document
      .querySelector(".peek-resize")
      ?.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
  });
}

describe("the panel's kept width", () => {
  it("opens at the width kept for the bot, not at the default", () => {
    mount(pane({ bot: "a", width: 612, set: () => {} }));
    expect(peekW()).toBe("612px");
  });

  it("opens at the default for a bot with none kept", () => {
    mount(pane({ bot: "b", width: null, set: () => {} }));
    expect(peekW()).toBe("");
  });

  it("keeps a width the user sets, and gives it back to a panel opened again", () => {
    const set = vi.fn();
    mount(pane({ bot: "a", width: null, set }));
    press("End");
    expect(set).toHaveBeenLastCalledWith(840);
    expect(peekW()).toBe("840px");

    act(() => root?.unmount());
    host?.remove();
    mount(pane({ bot: "a", width: 840, set }));
    expect(peekW()).toBe("840px");
  });

  it("goes back to the default, and keeps nothing, on Enter", () => {
    const set = vi.fn();
    mount(pane({ bot: "a", width: 612, set }));
    press("Enter");
    expect(set).toHaveBeenLastCalledWith(null);
    expect(peekW()).toBe("");
  });

  it("takes the new bot's width when the chat beside it changes under an open panel", () => {
    const set = vi.fn();
    mount(pane({ bot: "a", width: 612, set }));
    expect(peekW()).toBe("612px");
    act(() => root?.render(pane({ bot: "b", width: 700, set })));
    expect(peekW()).toBe("700px");
    act(() => root?.render(pane({ bot: "c", width: null, set })));
    expect(peekW()).toBe("");
  });

  it("shows no more than the chat column allows, and the kept width itself is not cut", () => {
    const kept = { bot: "a", width: 800, set: () => {} };
    // A 700px column leaves the thread its 280px: 420 is the most the panel gets.
    Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 700 });
    mount(pane(kept));
    expect(peekW()).toBe("420px");
    // A wider window gives the full 800 back: the kept value was never changed.
    act(() => root?.unmount());
    host?.remove();
    Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 1200 });
    mount(pane(kept));
    expect(peekW()).toBe("800px");
  });

  it("works with nothing to keep it in, as before", () => {
    mount(pane(null));
    press("End");
    expect(peekW()).toBe("840px");
  });

  it("covers the chat when the column cannot keep a readable panel beside it", () => {
    Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 500 });
    mount(pane({ bot: "a", width: 800, set: () => {} }));
    expect(host?.classList.contains("peek-cover")).toBe(true);
    expect(host?.classList.contains("peek-screen")).toBe(false);
    // A saved width must not pad the chat out from under the cover.
    expect(peekW()).toBe("");
  });

  it("covers the window when the column is narrower than the panel", () => {
    Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 300 });
    mount(pane({ bot: "a", width: 800, set: () => {} }));
    expect(host?.classList.contains("peek-cover")).toBe(true);
    expect(host?.classList.contains("peek-screen")).toBe(true);
    expect(peekW()).toBe("");
  });
});
