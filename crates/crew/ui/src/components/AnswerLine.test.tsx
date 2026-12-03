/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { ChatMessage, ChoiceCard } from "../types";
import { AnswerLine, answerTitle } from "./AnswerLine";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});
vi.mock("../api", () => ({ api: { openPath: vi.fn() } }));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  document.querySelectorAll(".modal").forEach((m) => m.remove());
});

function mount(message: ChatMessage, card: ChoiceCard | null = null) {
  const onSend = vi.fn();
  const onCancel = vi.fn();
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(<AnswerLine message={message} card={card} onSend={onSend} onCancel={onCancel} />));
  return { onSend, onCancel };
}

const answer = (queued: boolean): ChatMessage => ({
  id: "a1",
  role: "user",
  from: "user",
  text: "어느 쪽으로 갈까요? → 직접 쓴 답이에요",
  ts: 1,
  queued,
  answer: true,
});

const card: ChoiceCard = {
  id: "c1",
  state: "answered",
  title: "배포 순서",
  answer_row: "a1",
  questions: [
    {
      question: "어느 쪽으로 갈까요?",
      options: [
        { id: "o1", label: "A" },
        { id: "o2", label: "B" },
      ],
      selected: ["o2"],
      other: "직접 쓴 답이에요",
      fields: [{ id: "f1", label: "비밀번호", value: "hunter2", secret: true }],
    },
    { question: "건너뛴 질문", options: [], selected: [] },
  ],
} as unknown as ChoiceCard;

const button = (text: string) =>
  [...(host?.querySelectorAll("button") ?? [])].find((b) => b.textContent === text);

describe("AnswerLine", () => {
  it("waits with send now and cancel while the bot is busy", () => {
    const { onSend, onCancel } = mount(answer(true));
    expect(host?.textContent).toContain("지금 작업이 완료되면 \"어느 쪽으로 갈까요?\"의 답변을 확인할게요.");
    act(() => button("바로전송")?.click());
    act(() => button("취소")?.click());
    expect(onSend).toHaveBeenCalledTimes(1);
    expect(onCancel).toHaveBeenCalledTimes(1);
  });

  it("stays, saying it was answered, once it went to the bot, by the card's title", () => {
    mount(answer(false), card);
    expect(host?.textContent).toBe("배포 순서의 답변을 완료했어요");
    expect(button("바로전송")).toBeUndefined();
  });

  it("opens the card itself, as the thread draws it", () => {
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
    act(() =>
      root?.render(
        <AnswerLine message={answer(false)} card={card} cardView={<div className="the-card">카드 그대로</div>} />,
      ),
    );
    act(() => host?.querySelector<HTMLButtonElement>(".sent-answer-open")?.click());
    const modal = document.querySelector(".answer-modal");
    expect(modal?.textContent).toContain("배포 순서 · 내 답변");
    expect(modal?.querySelector(".the-card")?.textContent).toBe("카드 그대로");
  });

  it("shows the line's own words when the card is not in the chat", () => {
    mount(answer(false));
    act(() => host?.querySelector<HTMLButtonElement>(".sent-answer-open")?.click());
    expect(document.querySelector(".answer-modal")?.textContent).toContain("어느 쪽으로 갈까요? → 직접 쓴 답이에요");
  });
});

describe("answerTitle", () => {
  it("is the card's title, else its first question, else the line's", () => {
    expect(answerTitle(card, "x → y")).toBe("배포 순서");
    expect(answerTitle({ ...card, title: null }, "x → y")).toBe("어느 쪽으로 갈까요?");
    expect(answerTitle(null, "x → y")).toBe("x");
  });
});
