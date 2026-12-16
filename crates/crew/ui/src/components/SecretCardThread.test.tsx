/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { waiting } from "../messagePage";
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

const me = { id: "a", name: "설계", cli: "claude", status: "idle", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo;
const card = (more: Partial<ChatMessage> = {}): ChatMessage => ({
  id: "s1",
  role: "assistant",
  from: "a",
  ts: 1,
  text: "",
  secret: {
    id: "sec-1",
    fields: [{ name: "API_KEY", domains: ["api.example.com"] }],
    scope: "bot",
    storage: "memory",
    keychain: false,
    state: "pending",
  },
  ...more,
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

describe("a secret card in a chat", () => {
  it("shows though its message has no words", () => {
    draw([card()]);
    expect(host.querySelector(".secret-card")).not.toBeNull();
  });

  it("stays in the chat, not folded into a teammate's notes, when asked for on their work", () => {
    draw([card({ peer: "b" })]);
    expect(host.querySelector(".secret-card")).not.toBeNull();
  });

  it("counts as waiting on the user until it is done", () => {
    expect(waiting(card())).toBe(true);
    expect(waiting(card({ secret: { ...card().secret!, state: "saved" } }))).toBe(false);
  });
});
