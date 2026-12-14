/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, Group } from "../types";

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
const renamed = vi.fn();
const toggled = vi.fn();
const taken = vi.fn();

const bot = (id: string, name: string): AgentInfo =>
  ({ id, name, status: "idle", cmd: [], cwd: "", routines: [] }) as unknown as AgentInfo;
const AGENTS = [bot("a", "설계자"), bot("b", "디자이너"), bot("c", "리뷰어")];
const FOLDER: Group = { id: "g1", name: "팀", collapsed: true, items: ["agent:c"] };

function draw(renameBot: string | null = null) {
  const noop = () => {};
  act(() =>
    root!.render(
      <Sidebar
        agents={AGENTS}
        groups={[FOLDER]}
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
        onToggleGroup={toggled}
        onRenameGroup={noop}
        onStartRenameGroup={noop}
        onRenameAgent={renamed}
        renameBot={renameBot}
        onRenameBotTaken={taken}
        onRenameDone={noop}
        onMove={noop}
        onReorderGroup={noop}
      />,
    ),
  );
}

function mount(renameBot: string | null = null) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  draw(renameBot);
}

const row = (name: string) =>
  [...host!.querySelectorAll<HTMLElement>(".rail-row")].find((r) => r.textContent?.includes(name))!;
const input = () => host!.querySelector<HTMLInputElement>(".agent-name-input");

function type(value: string) {
  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
  act(() => {
    set.call(input()!, value);
    input()!.dispatchEvent(new Event("input", { bubbles: true }));
  });
}
function key(k: string) {
  act(() => {
    input()!.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  for (const f of [selected, renamed, toggled, taken]) f.mockClear();
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
  (document as unknown as { elementsFromPoint: () => Element[] }).elementsFromPoint = () => [];
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("renaming a bot in the sidebar", () => {
  it("opens the name field in the row its menu asked for, and saves once on Enter", () => {
    mount();
    expect(input()).toBeNull();
    draw("b");
    expect(taken).toHaveBeenCalled();
    expect(host!.querySelector('[data-rail-row="agent:b"] .agent-name-input')).toBe(input());
    act(() => {
      vi.runOnlyPendingTimers();
    });
    expect(document.activeElement).toBe(input());
    type("디");
    type("디자");
    type("디자이너 2");
    expect(renamed).not.toHaveBeenCalled();
    key("Enter");
    expect(renamed).toHaveBeenCalledTimes(1);
    expect(renamed).toHaveBeenCalledWith("b", "디자이너 2");
    expect(input()).toBeNull();
  });

  it("drops the edit on Esc, and saves nothing empty or unchanged", () => {
    mount("a");
    type("다른 이름");
    key("Escape");
    expect(input()).toBeNull();
    draw(null);
    draw("a");
    type("  ");
    key("Enter");
    draw(null);
    draw("a");
    type("설계자");
    act(() => {
      input()!.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    });
    expect(renamed).not.toHaveBeenCalled();
  });

  it("opens a folded-away folder first, so the row is there to edit", () => {
    mount();
    draw("c");
    expect(toggled).toHaveBeenCalledWith("g1");
  });

  it("edits on a double click anywhere on the name line, while one click still picks the bot", () => {
    mount();
    const r = row("설계자");
    act(() => r.click());
    expect(selected).toHaveBeenCalledWith("a");
    expect(input()).toBeNull();
    // Beside the letters, on the line itself.
    act(() => {
      r.querySelector(".agent-name")!.dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true }));
    });
    expect(host!.querySelector('[data-rail-row="agent:a"] .agent-name-input')).not.toBeNull();
  });

  it("does not start a drag from a press in the name field", () => {
    mount("a");
    act(() => {
      input()!.dispatchEvent(
        new PointerEvent("pointerdown", { pointerId: 1, button: 0, buttons: 1, clientX: 10, clientY: 10, bubbles: true, pointerType: "mouse" }),
      );
      window.dispatchEvent(new PointerEvent("pointermove", { pointerId: 1, buttons: 1, clientX: 10, clientY: 60, bubbles: true }));
    });
    expect(document.documentElement.classList.contains("rail-dragging")).toBe(false);
  });
});
