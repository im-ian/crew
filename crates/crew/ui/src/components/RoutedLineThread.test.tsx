/**
 * @vitest-environment happy-dom
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, ChatMessage, ChoiceCard } from "../types";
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

const bot = (id: string, name: string) =>
  ({ id, name, cli: "claude", status: "idle", cmd: [], cwd: "", routines: [] }) as unknown as AgentInfo;
const agents = [bot("me", "개발자"), bot("pm", "PM")];
const asked = (id: string, text: string, over: Partial<ChoiceCard> = {}): ChatMessage => ({
  id,
  role: "assistant",
  from: "me",
  ts: 2,
  text,
  choice: {
    id: "c-" + id,
    state: "pending",
    title: "백오피스 배포",
    questions: [{ question: "포함할까요?", options: [{ id: "a", label: "네" }] }],
    routed: { to: "pm" },
    ...over,
  },
});

function draw(messages: ChatMessage[]) {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  act(() =>
    root.render(
      <ChatThread messages={messages} agents={agents} selected="me" selectedKind="agent" currentAgent={agents[0]} stick={false} onStick={() => {}} />,
    ),
  );
}

describe("the line for a question another bot answers", () => {
  it("is a line of the chat beside the balloon it came with, not inside its column", () => {
    draw([asked("a1", "확인을 요청합니다.", { state: "answered" })]);
    const line = host.querySelector(".route-line")!;
    expect(line.textContent).toContain("사용자가 답했어요.");
    expect(line.closest(".row")).toBeNull();
    expect(line.closest(".channel-msg")).toBeNull();
    // The same box a "대화했어요" line stands in, so both share its middle.
    expect(line.parentElement!.className).toBe("route-row");
    expect(line.parentElement!.parentElement!.className).toBe("msg-grow");
    expect(host.querySelector(".row .bubble")?.textContent).toContain("확인을 요청합니다.");
    expect(host.querySelectorAll(".route-line")).toHaveLength(1);
    expect(host.querySelectorAll('[data-msg-id="a1"]')).toHaveLength(1);
  });

  it("stands alone with no empty balloon, whatever it says, and leaves the face on the words above", () => {
    const states: Partial<ChoiceCard>[] = [
      {},
      { routed: { to: "pm", copy: "x" } },
      { state: "closed", closed_by_bot: { reason: "" } },
      { state: "closed", closed_by_user: true },
      { state: "closed" },
    ];
    draw([
      { id: "a0", role: "assistant", from: "me", ts: 1, text: "작업을 시작했어요." } as ChatMessage,
      ...states.map((s, i) => asked("q" + i, "", s)),
    ]);
    const lines = [...host.querySelectorAll(".route-line")];
    expect(lines.map((l) => l.querySelector(".route-said")!.textContent)).toEqual([
      "PM에게 물었어요.",
      "PM의 채팅에서 사용자에게 물어요.",
      "질문을 취소했어요.",
      "사용자가 카드를 닫았어요.",
      "질문이 닫혔어요.",
    ]);
    expect(lines.every((l) => !l.closest(".row"))).toBe(true);
    expect(host.querySelectorAll(".row")).toHaveLength(1);
    expect(host.querySelector('[data-msg-id="a0"]')!.className).toContain("face-end");
    // A jump to the message still finds it.
    expect(host.querySelector('[data-msg-id="q0"] .route-line')).not.toBeNull();
  });

  it("is as wide as its words, in the middle, and only the title is cut", () => {
    const css = readFileSync(resolve(__dirname, "../styles.css"), "utf8");
    const rule = (name: string) => css.match(new RegExp(`^\\${name} \\{([^}]*)\\}`, "m"))![1];
    expect(rule(".route-row")).toMatch(/justify-content: center/);
    expect(rule(".route-line")).not.toMatch(/(^|\s)width:/);
    expect(rule(".route-line")).toMatch(/max-width: 92%/);
    expect(rule(".note-run")).toMatch(/max-width: 92%/);
    expect(rule(".route-said")).toMatch(/flex: none/);
    expect(rule(".route-about")).toMatch(/text-overflow: ellipsis/);
  });
});
