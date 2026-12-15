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

const bot = (compacting: boolean) =>
  ({ id: "a", name: "개발자", cli: "claude", status: "working", cmd: [], cwd: "", routines: [], compacting }) as unknown as AgentInfo;
const asked: ChatMessage = { id: "u1", role: "user", from: "user", ts: 1, text: "계속해 줘" };
const oldNote: ChatMessage = { id: "c1", role: "system", from: "crew", ts: 2, text: "이전 대화는 압축됐어요.", kind: "compact" };
const answering: ChatMessage = { id: "r1", role: "assistant", from: "a", ts: 3, text: "이어서 볼게요." };

function draw(messages: ChatMessage[], compacting: boolean, streaming = true) {
  if (!host?.isConnected) {
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  }
  const a = bot(compacting);
  act(() =>
    root.render(
      <ChatThread
        messages={messages}
        agents={[a]}
        selected="a"
        selectedKind="agent"
        currentAgent={a}
        streaming={streaming}
        stick
        onStick={() => {}}
        onSelectAgent={() => {}}
        onReply={() => {}}
        onAnswerChoice={() => {}}
        onApprove={() => {}}
      />,
    ),
  );
}

const folding = () => host.querySelector(".bubble.streaming.compacting");

describe("a compact in the chat", () => {
  it("says so in the wait dots' balloon while it runs, before any reply", () => {
    draw([asked], true);
    expect(folding()?.textContent).toContain("대화를 압축 중이에요");
    draw([asked], false);
    expect(folding()).toBeNull();
    expect(host.querySelector(".bubble.streaming")).not.toBeNull();
  });

  it("says so under a reply already coming out, and leaves the reply as it is", () => {
    draw([asked, answering], true);
    expect(folding()?.textContent).toContain("대화를 압축 중이에요");
    expect(host.querySelector('[data-msg-id="r1"]')?.textContent).toContain("이어서 볼게요.");
    draw([asked, answering], false);
    expect(folding()).toBeNull();
  });

  it("hides an older chat's compacted line", () => {
    draw([asked, oldNote, answering], false, false);
    expect(host.textContent).not.toContain("이전 대화는 압축됐어요");
    expect(host.querySelector('[data-msg-id="c1"]')).toBeNull();
  });
});
