/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { setFocusedAt } from "../press";
import type { AgentInfo } from "../types";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

import { Sidebar } from "./Sidebar";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;
const selected = vi.fn();
const moved = vi.fn();
const reordered = vi.fn();

const bot = (id: string, name: string): AgentInfo =>
  ({ id, name, status: "idle", cmd: [], cwd: "", routines: [] }) as unknown as AgentInfo;

function mount() {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  const noop = () => {};
  act(() =>
    root!.render(
      <Sidebar
        agents={[bot("a", "설계자"), bot("b", "디자이너")]}
        groups={[]}
        ungrouped={["agent:a", "agent:b"]}
        selected={null}
        selectedKind="agent"
        query=""
        renamingId={null}
        onQuery={noop}
        onSelectAgent={selected}
        onCreateMenu={noop}
        onAgentCtx={noop}
        onGroupCtx={noop}
        onGroupMenu={noop}
        onGroupNewBot={noop}
        onToggleGroup={noop}
        onRenameGroup={noop}
        onStartRenameGroup={noop}
        onRenameAgent={noop}
        onRenameDone={noop}
        onMove={moved}
        onReorderGroup={reordered}
      />,
    ),
  );
}

const row = (name: string) =>
  [...host!.querySelectorAll<HTMLElement>(".rail-row")].find((r) => r.textContent?.includes(name))!;
const dragging = () => document.documentElement.classList.contains("rail-dragging");

function press(el: Element, x: number, y: number) {
  act(() => {
    el.dispatchEvent(new PointerEvent("pointerdown", { pointerId: 1, button: 0, buttons: 1, clientX: x, clientY: y, bubbles: true, pointerType: "mouse" }));
  });
}
function move(x: number, y: number, buttons: number) {
  act(() => {
    window.dispatchEvent(new PointerEvent("pointermove", { pointerId: 1, buttons, clientX: x, clientY: y, bubbles: true, pointerType: "mouse" }));
  });
}
function release(x: number, y: number) {
  act(() => {
    window.dispatchEvent(new PointerEvent("pointerup", { pointerId: 1, buttons: 0, clientX: x, clientY: y, bubbles: true, pointerType: "mouse" }));
  });
}

beforeEach(() => {
  // Where the pointer lands is not under test.
  (document as unknown as { elementsFromPoint: () => Element[] }).elementsFromPoint = () => [];
  (document as unknown as { elementFromPoint: () => Element | null }).elementFromPoint = () => null;
  selected.mockClear();
  moved.mockClear();
  reordered.mockClear();
  setFocusedAt(Number.NEGATIVE_INFINITY);
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  document.documentElement.classList.remove("rail-dragging");
  vi.restoreAllMocks();
});

describe("dragging a bot in the sidebar", () => {
  it("moves a bot with the button held, as before", () => {
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
    mount();
    press(row("디자이너"), 50, 50);
    move(50, 70, 1);
    expect(dragging()).toBe(true);
    expect(document.querySelector(".rail-ghost")).not.toBeNull();
    release(50, 70);
    expect(dragging()).toBe(false);
  });

  it("does not start a drag from the click that brings the window to the front, and still picks the bot", () => {
    vi.spyOn(document, "hasFocus").mockReturnValue(false);
    mount();
    const r = row("설계자");
    press(r, 50, 50);
    move(50, 90, 1);
    expect(dragging()).toBe(false);
    release(50, 90);
    act(() => r.click());
    expect(selected).toHaveBeenCalledWith("a");
  });

  it("also when the focus came a moment before the press", () => {
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
    mount();
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    press(row("설계자"), 50, 50);
    move(50, 90, 1);
    expect(dragging()).toBe(false);
  });

  it("lets go of a press whose release never came, instead of following the mouse", () => {
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
    mount();
    const r = row("설계자");
    press(r, 50, 50);
    // No pointerup: the mouse just moves on with no button down.
    move(60, 120, 0);
    move(70, 200, 0);
    expect(dragging()).toBe(false);
    expect(moved).not.toHaveBeenCalled();
    expect(reordered).not.toHaveBeenCalled();
    // The next click is a plain click.
    act(() => r.click());
    expect(selected).toHaveBeenCalledWith("a");
  });

  it("drops a drag already going, landing nothing, when the window loses the focus", () => {
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
    mount();
    press(row("설계자"), 50, 50);
    move(50, 90, 1);
    expect(dragging()).toBe(true);
    act(() => {
      window.dispatchEvent(new Event("blur"));
    });
    expect(dragging()).toBe(false);
    release(50, 90);
    expect(moved).not.toHaveBeenCalled();
    expect(reordered).not.toHaveBeenCalled();
  });
});
