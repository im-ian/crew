/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, ChatMessage, ChoiceCard } from "../types";
import { AnswerLine, answerTitle } from "./AnswerLine";
import { ChatThread } from "./ChatThread";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});
vi.mock("../api", () => ({ api: { openPath: vi.fn() } }));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
window.matchMedia = ((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} })) as never;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  document.querySelectorAll(".modal").forEach((m) => m.remove());
});

function mount(message: ChatMessage, card: ChoiceCard | null = null) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(<AnswerLine message={message} card={card} />));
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
  it("stays, saying it was answered, once it went to the bot, by the card's title", () => {
    mount(answer(false), card);
    expect(host?.textContent).toBe("배포 순서의 답변을 완료했어요.");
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
    expect(modal?.querySelector(".dialog-label")?.textContent).toBe("내 답변");
    expect(modal?.querySelector(".dialog-title")?.textContent).toBe("배포 순서");
    expect(modal?.querySelector(".the-card")?.textContent).toBe("카드 그대로");
  });

  it("draws the sheet on the page body, above the composer, not inside the thread", () => {
    mount(answer(false), card);
    act(() => host?.querySelector<HTMLButtonElement>(".sent-answer-open")?.click());
    const modal = document.querySelector(".answer-modal");
    expect(modal).not.toBeNull();
    expect(host?.contains(modal ?? null)).toBe(false);
    expect(modal?.closest(".modal")?.parentElement).toBe(document.body);
  });

  it("shows the line's own words when the card is not in the chat", () => {
    mount(answer(false));
    act(() => host?.querySelector<HTMLButtonElement>(".sent-answer-open")?.click());
    expect(document.querySelector(".answer-modal")?.textContent).toContain("어느 쪽으로 갈까요? → 직접 쓴 답이에요");
  });
});

describe("a queued answer", () => {
  const bot = { id: "a", name: "시니어", cli: "claude", status: "working", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo;
  const waiting: ChoiceCard = {
    id: "c-wait",
    state: "answered",
    title: "머지 확인",
    delivery: "queued",
    answer_row: "ans",
    questions: [
      {
        question: "이대로 머지할까요?",
        options: [
          { id: "y", label: "이대로 머지" },
          { id: "n", label: "더 볼게요" },
        ],
        selected: ["y"],
      },
    ],
  };
  function thread(answerQueued: boolean) {
    const messages: ChatMessage[] = [
      { id: "q", role: "assistant", from: "a", ts: 1, text: "", choice: waiting },
      { id: "ans", role: "user", from: "user", ts: 2, text: "이대로 머지", queued: answerQueued, answer: true },
    ];
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
    act(() =>
      root?.render(
        <ChatThread
          messages={messages}
          agents={[bot]}
          selected="a"
          selectedKind="agent"
          currentAgent={bot}
          stick={false}
          onStick={() => {}}
          onCancelQueued={() => {}}
          onSendQueued={() => {}}
          onEditQueued={() => "saved"}
          onAnswerChoice={() => {}}
        />,
      ),
    );
  }

  it("is not drawn as a waiting line: the card says it waits, with Edit", () => {
    thread(true);
    expect(host?.querySelector(".sent-answer")).toBeNull();
    expect(host?.querySelector('[data-msg-id="ans"]')).toBeNull();
    expect(host?.querySelector(".queued")).toBeNull();
    expect(host?.querySelector(".queue-wait")).toBeNull();
    const cardEl = host?.querySelector(".choice-card");
    expect(cardEl).toBeTruthy();
    expect(cardEl?.classList.contains("is-folded")).toBe(false);
    expect(cardEl?.textContent).toContain("이대로 머지할까요?");
    expect(cardEl?.textContent).toContain("진행 중인 작업이 완료되면 질문 카드를 확인할게요.");
    expect(cardEl?.textContent).toContain("수정");
  });

  it("becomes the short line once it has gone, and the card is still there", () => {
    thread(false);
    expect(host?.querySelector(".sent-answer")?.textContent).toContain("머지 확인의 답변을 완료했어요.");
    expect(host?.querySelector('[data-msg-id="ans"].queued')).toBeNull();
    expect(host?.querySelector(".choice-card")).toBeTruthy();
  });
});

describe("answerTitle", () => {
  it("is the card's title, else its first question, else the line's", () => {
    expect(answerTitle(card, "x → y")).toBe("배포 순서");
    expect(answerTitle({ ...card, title: null }, "x → y")).toBe("어느 쪽으로 갈까요?");
    expect(answerTitle(null, "x → y")).toBe("x");
  });
});
