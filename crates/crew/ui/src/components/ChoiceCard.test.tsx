/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { ChoiceCard as ChoiceCardData } from "../types";
import { ChoiceCard } from "./ChatThread";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async () => null),
  convertFileSrc: (path: string) => `asset://localhost${encodeURI(path)}`,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;
let fileClick: ReturnType<typeof vi.spyOn> | undefined;

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

afterEach(() => {
  fileClick?.mockRestore();
  fileClick = undefined;
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
});

function pending(questions: ChoiceCardData["questions"]): ChoiceCardData {
  return { id: "ask-1", state: "pending", questions };
}

/** Counts clicks on the hidden file input, which is what opens the picker. */
function watchFileInput() {
  fileClick = vi.spyOn(HTMLInputElement.prototype, "click").mockImplementation(() => {});
  return fileClick;
}

function click(selector: string) {
  act(() => {
    host!.querySelector<HTMLElement>(selector)!.click();
  });
}

describe("a question card's file attach", () => {
  it("opens the picker from the + on 직접 입력, not from the row", () => {
    const spy = watchFileInput();
    mount(
      <ChoiceCard
        card={pending([{ question: "어느 쪽?", options: [{ id: "A", label: "첫째" }] }])}
        agents={[]}
        asker={null}
        onAnswer={() => {}}
      />,
    );
    const row = host!.querySelector(".choice-other")!;
    expect(row.tagName).toBe("DIV");
    expect(row.querySelector(".choice-other-input")?.getAttribute("data-placeholder")).toBe("직접 입력");
    click(".choice-other-input");
    click(".choice-other .choice-badge");
    expect(document.activeElement).toBe(row.querySelector(".choice-other-input"));
    expect(spy).not.toHaveBeenCalled();
    click(".choice-other .choice-attach");
    expect(spy).toHaveBeenCalledTimes(1);
  });

  it("opens the picker from the + on a typed field, not from the field", () => {
    const spy = watchFileInput();
    mount(
      <ChoiceCard
        card={pending([{ question: "메모", options: [], fields: [{ id: "note", label: "메모" }] }])}
        agents={[]}
        asker={null}
        onAnswer={() => {}}
      />,
    );
    click(".choice-field-label");
    click(".choice-field .mention-field");
    expect(spy).not.toHaveBeenCalled();
    click(".choice-field .choice-attach");
    expect(spy).toHaveBeenCalledTimes(1);
  });
});

describe("a question card its bot took back", () => {
  const closedByBot = (reason: string): ChoiceCardData => ({
    id: "ask-1",
    state: "closed",
    closed_by_bot: { reason },
    questions: [{ question: "어느 쪽?", options: [{ id: "A", label: "첫째" }] }],
  });

  it("is closed, takes no answer, and says the bot closed it and why", () => {
    const onAnswer = vi.fn();
    mount(<ChoiceCard card={closedByBot("구현이 답을 줘서 해결됨")} agents={[]} asker={null} onAnswer={onAnswer} />);
    const card = host!.querySelector(".choice-card")!;
    expect(card.classList.contains("is-closed")).toBe(true);
    expect(host!.querySelector(".choice-closed")?.textContent).toBe("닫힘");
    expect(host!.querySelector(".choice-closed-note")?.textContent).toBe("봇이 닫았어요 · 구현이 답을 줘서 해결됨");
    // Nothing to submit, nothing to close, no free-text row.
    expect(host!.querySelector(".choice-submit")).toBeNull();
    expect(host!.querySelector(".choice-close")).toBeNull();
    expect(host!.querySelector(".choice-other-input")).toBeNull();
    expect(onAnswer).not.toHaveBeenCalled();
  });

  it("says only that the bot closed it when it gave no reason", () => {
    mount(<ChoiceCard card={closedByBot("")} agents={[]} asker={null} onAnswer={() => {}} />);
    expect(host!.querySelector(".choice-closed-note")?.textContent).toBe("봇이 닫았어요");
  });

  it("shows a card the user closed as before, with no note", () => {
    const card: ChoiceCardData = { ...closedByBot(""), closed_by_bot: undefined };
    mount(<ChoiceCard card={card} agents={[]} asker={null} onAnswer={() => {}} />);
    expect(host!.querySelector(".choice-closed")?.textContent).toBe("닫힘");
    expect(host!.querySelector(".choice-closed-note")).toBeNull();
  });
});
