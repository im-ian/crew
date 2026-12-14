/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { replyStarted } from "../deliveryPref";
import { translate } from "../i18n";
import type { AgentInfo, ChatMessage } from "../types";
import { ChatThread } from "./ChatThread";
import { Composer } from "./Composer";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

window.matchMedia = ((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} })) as never;

let root: Root;
let host: HTMLDivElement;

function draw(node: ReactNode) {
  if (!host?.isConnected) {
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  }
  act(() => root.render(node));
}

afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
});

const bot = { id: "a", name: "개발자", cli: "claude", status: "working", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo;
const asked: ChatMessage = { id: "u1", role: "user", from: "user", ts: 1, text: "설명해 줘" };
const answering = (text: string): ChatMessage => ({ id: "r1", role: "assistant", from: "a", ts: 2, text });

/** The composer as the window wires it while the bot works, on 인터럽트. */
async function send(messages: ChatMessage[], key: KeyboardEventInit = {}) {
  const onSend = vi.fn(async () => true);
  draw(
    <Composer
      agents={[bot]}
      selected="a"
      selectedKind="agent"
      placeholder="메시지"
      canSteer
      delivery="interrupt"
      replying={replyStarted(messages, "a")}
      onSend={onSend}
    />,
  );
  const box = host.querySelector<HTMLElement>(".composer-input")!;
  act(() => {
    box.textContent = "하나 더";
    box.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await act(async () => {
    box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true, ...key }));
  });
  return onSend;
}

describe("a message sent while an answer is coming out", () => {
  it("waits its turn instead of stopping the answer", async () => {
    const onSend = await send([asked, answering("먼저 ")]);
    expect(onSend).toHaveBeenCalledWith("하나 더", false);
  });

  it("still cuts in with ⌘⇧Enter", async () => {
    const onSend = await send([asked, answering("먼저 ")], { metaKey: true, shiftKey: true });
    expect(onSend).toHaveBeenCalledWith("하나 더", true);
  });

  it("still cuts in before anything of the answer is out", async () => {
    const onSend = await send([asked]);
    expect(onSend).toHaveBeenCalledWith("하나 더", true);
  });

  it("leaves the answer's balloon in place, and it goes on growing", () => {
    const thread = (messages: ChatMessage[]) => (
      <ChatThread
        messages={messages}
        agents={[bot]}
        selected="a"
        selectedKind="agent"
        currentAgent={bot}
        streaming
        stick
        onStick={() => {}}
        onSelectAgent={() => {}}
        onReply={() => {}}
        onAnswerChoice={() => {}}
        onApprove={() => {}}
      />
    );
    const balloon = () => host.querySelector('[data-msg-id="r1"] .bubble.incoming');
    draw(thread([asked, answering("먼저 ")]));
    const before = balloon();
    expect(before?.textContent).toContain("먼저");

    // The line on its way, then the daemon's waiting row: the answer is above both.
    const next: ChatMessage = { id: "u-2", role: "user", from: "user", ts: 3, text: "하나 더" };
    draw(thread([asked, answering("먼저 "), { ...next, optimistic: true }]));
    draw(thread([asked, answering("먼저 원인을 "), { ...next, queued: true }]));
    draw(thread([asked, answering("먼저 원인을 봤어요."), { ...next, queued: true }]));

    expect(balloon()).toBe(before);
    expect(before?.textContent).toContain("먼저 원인을 봤어요.");
    const rows = [...host.querySelectorAll("[data-msg-id]")].map((el) => el.getAttribute("data-msg-id"));
    expect(rows.indexOf("r1")).toBeLessThan(rows.indexOf("u-2"));
  });
});
