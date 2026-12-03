/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { ChatMessage } from "../types";
import { AnswerLine } from "./AnswerLine";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
});

function mount(message: ChatMessage, onSend = vi.fn(), onCancel = vi.fn()) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(<AnswerLine message={message} onSend={onSend} onCancel={onCancel} />));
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

describe("AnswerLine", () => {
  it("waits with send now and cancel while the bot is busy", () => {
    const { onSend, onCancel } = mount(answer(true));
    expect(host?.textContent).toContain("어느 쪽으로 갈까요?의 답변을 보냈어요 · 대기 중");
    const [send, cancel] = [...(host?.querySelectorAll("button") ?? [])];
    act(() => send.click());
    act(() => cancel.click());
    expect(onSend).toHaveBeenCalledTimes(1);
    expect(onCancel).toHaveBeenCalledTimes(1);
  });

  it("stays, saying it was answered, once it went to the bot", () => {
    mount(answer(false));
    expect(host?.textContent).toBe("어느 쪽으로 갈까요?의 답변을 완료했어요");
    expect(host?.querySelector("button")).toBeNull();
    // The whole answer is there on hover.
    expect(host?.querySelector(".answer-line")?.getAttribute("title")).toContain("직접 쓴 답이에요");
  });
});
