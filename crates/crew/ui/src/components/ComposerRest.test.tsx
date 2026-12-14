/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo } from "../types";
import { Composer } from "./Composer";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

vi.mock("../api", async (load) => {
  const real = await load<typeof import("../api")>();
  return { ...real, api: { ...real.api, listSkills: vi.fn(async () => []) } };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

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

const bots = [{ id: "a", name: "개발자", status: "idle", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo];

function composer() {
  mount(<Composer agents={bots} selected="a" selectedKind="agent" placeholder="메시지" onSend={vi.fn(async () => true)} />);
  const box = document.querySelector<HTMLElement>(".composer-input")!;
  box.style.minHeight = "32px";
  Object.defineProperty(box, "scrollHeight", { configurable: true, get: () => 96 });
  return box;
}

function typeLines(box: HTMLElement) {
  act(() => {
    box.innerHTML = "한 줄<br>두 줄<br>세 줄";
    box.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

function cardOption() {
  const card = document.createElement("div");
  card.className = "choice-card is-pending";
  const option = document.createElement("button");
  option.type = "button";
  option.className = "choice-option";
  option.textContent = "머지";
  card.appendChild(option);
  document.body.appendChild(card);
  return option;
}

describe("a tall draft sits down for a question card", () => {
  it("folds to one line when an option is clicked, keeps the draft, and grows when the field is focused", () => {
    const box = composer();
    typeLines(box);
    expect(box.style.height).toBe("96px");
    act(() => box.focus());

    const option = cardOption();
    act(() => {
      option.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
      option.dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
      option.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    });

    expect(box.classList.contains("is-resting")).toBe(true);
    expect(box.style.height).toBe("32px");
    expect(box.innerHTML).toContain("세 줄");
    expect(document.activeElement).not.toBe(box);

    act(() => {
      box.dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
    });
    expect(box.classList.contains("is-resting")).toBe(false);
    expect(box.style.height).toBe("96px");
    expect(box.innerHTML).toContain("세 줄");
  });

  it("folds when focus moves to the card from the keyboard, before any click", () => {
    const box = composer();
    typeLines(box);
    const option = cardOption();
    act(() => {
      option.dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
    });
    expect(box.classList.contains("is-resting")).toBe(true);
    expect(box.style.height).toBe("32px");
    expect(box.innerHTML).toContain("세 줄");
  });
});
