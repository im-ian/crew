/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { REPLY_FLOW_MS, useReplyFlow } from "../deliveryPref";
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
function Window({ messages, onSend }: { messages: ChatMessage[]; onSend: () => Promise<boolean> }) {
  const replyFlowing = useReplyFlow(messages, "a");
  return (
    <Composer
      agents={[bot]}
      selected="a"
      selectedKind="agent"
      placeholder="메시지"
      canSteer
      delivery="interrupt"
      replyFlowing={replyFlowing}
      onSend={onSend}
    />
  );
}

const onSend = vi.fn(async () => true);
const show = (...messages: ChatMessage[]) => draw(<Window messages={messages} onSend={onSend} />);
const later = (ms: number) => act(() => void vi.advanceTimersByTime(ms));

async function enter(key: KeyboardEventInit = {}) {
  onSend.mockClear();
  const box = host.querySelector<HTMLElement>(".composer-input")!;
  act(() => {
    box.textContent = "하나 더";
    box.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await act(async () => {
    box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true, ...key }));
  });
}
const waited = () => expect(onSend).toHaveBeenCalledWith("하나 더", false);
const cutIn = (how: true | "in-order" = "in-order") => expect(onSend).toHaveBeenCalledWith("하나 더", how);

/** The answer streams in: a row, then more words in it. */
function stream() {
  vi.useFakeTimers();
  show(asked);
  show(asked, answering("먼저 "));
  later(100);
  show(asked, answering("먼저 원인을 "));
}

describe("a message sent while the bot works", () => {
  afterEach(() => void vi.useRealTimers());

  it("waits its turn while the answer's words are coming out", async () => {
    stream();
    later(REPLY_FLOW_MS - 100);
    await enter();
    waited();
  });

  it("still cuts in then with ⌘⇧Enter", async () => {
    stream();
    await enter({ metaKey: true, shiftKey: true });
    cutIn(true);
  });

  it("cuts in while the bot is on a tool", async () => {
    stream();
    const tool: ChatMessage = { id: "t1", role: "system", from: "Bash", kind: "tool", ts: 3, text: "npm test" };
    show(asked, answering("먼저 원인을 "), tool);
    later(REPLY_FLOW_MS);
    await enter();
    cutIn();
    // The same balloon goes on after the tool: waiting again.
    show(asked, answering("먼저 원인을 봤어요."), tool);
    await enter();
    waited();
  });

  it("cuts in once the words have stopped, sealing trim or not", async () => {
    stream();
    later(REPLY_FLOW_MS);
    show(asked, answering("먼저 원인을"));
    await enter();
    cutIn();
  });

  it("cuts in before anything of the answer is out, and on a chat just opened", async () => {
    show(asked);
    await enter();
    cutIn();
    show(asked, answering("긴 답이 벌써 여기까지 왔어요."));
    await enter();
    cutIn();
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
