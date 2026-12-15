/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, ChatMessage } from "../types";
import { ChatThread } from "./ChatThread";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
window.matchMedia = ((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} })) as never;

let root: Root;
let host: HTMLDivElement;
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
});

const me = { id: "a", name: "구현", cli: "claude", status: "idle", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo;
const asked = (closeRow: string): ChatMessage => ({
  id: "c1",
  role: "assistant",
  from: "a",
  ts: 1,
  text: "",
  choice: {
    id: "ask-1",
    state: "closed",
    closed_by_user: true,
    close_row: closeRow,
    title: "다음 단계 고르기",
    questions: [{ question: "다음 단계로 무엇을 할까요?", options: [{ id: "A", label: "머지" }] }],
  },
});

function draw(messages: ChatMessage[]) {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  act(() =>
    root.render(
      <ChatThread
        messages={messages}
        agents={[me]}
        selected="a"
        selectedKind="agent"
        currentAgent={me}
        streaming={false}
        stick
        onStick={() => {}}
        onSelectAgent={() => {}}
        onReply={() => {}}
      />,
    ),
  );
}

const line = () => host.querySelector(".choice-closed-line")?.textContent;
const mine = () => [...host.querySelectorAll(".row.me .bubble")].map((b) => b.textContent);

describe("words left on closing a card", () => {
  it("show on the card's last line instead of as the user's own bubble", () => {
    draw([asked("u9"), { id: "u9", role: "user", from: "user", ts: 2, text: "작업 무시" }]);
    expect(line()).toBe("카드를 닫았어요 · 작업 무시");
    expect(mine()).not.toContain("작업 무시");
  });

  it("stay in the bot's line too while they still wait there, to change or take back", () => {
    draw([asked("u9"), { id: "u9", role: "user", from: "user", ts: 2, text: "작업 무시", queued: true }]);
    expect(line()).toBe("카드를 닫았어요 · 작업 무시");
    expect(host.querySelector('[data-msg-id="u9"]')).not.toBeNull();
  });

  it("are none when the close carried no words, and the line that carried it goes too", () => {
    draw([asked("r1"), { id: "r1", role: "user", from: "user", ts: 2, text: "사용자가 카드를 닫았어요: 다음 단계 고르기.", answer: true }]);
    expect(line()).toBe("카드를 닫았어요");
    expect(host.querySelector('[data-msg-id="r1"]')).toBeNull();
  });
});
