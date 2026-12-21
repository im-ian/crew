/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, ChatMessage } from "../types";
import { ChatThread } from "./ChatThread";
import { PeekRoom } from "./PeekRoom";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
let phone = false;
window.matchMedia = ((q: string) => ({
  matches: phone && q.includes("max-width: 640px"),
  media: q,
  addEventListener() {},
  removeEventListener() {},
})) as never;

let root: Root;
let host: HTMLDivElement;
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
});

const agent = (id: string, name: string, status: string) =>
  ({ id, name, cli: "claude", status, cmd: [], cwd: "", routines: [] }) as unknown as AgentInfo;
const me = agent("a", "구현", "working");
const rev = agent("rev", "리뷰어", "idle");
const tell = (id: string, ts: number, text: string): ChatMessage =>
  ({ id, role: "system", from: "rev", kind: "received", ts, text: "[crew from:rev]\n" + text });
const side: ChatMessage[] = [
  { id: "a1", role: "assistant", from: "a", peer: "rev", ts: 1, text: "사이드바 접기 올렸어요." },
  tell("r1", 2, "폭 계산은 좋아요."),
  tell("r2", 3, "다크에서 그림자도 봐 주세요."),
  { id: "a2", role: "assistant", from: "a", peer: "rev", ts: 4, text: "그림자 낮췄어요." },
];

function render(node: React.ReactNode) {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  act(() => root.render(node));
}

const row = (id: string) => host.querySelector(`[data-msg-id="${id}"]`)!;

describe("faces on a phone", () => {
  it("puts a small face before each name line in the side chat, and the name once per run", () => {
    phone = true;
    render(<PeekRoom peerId="rev" self={me} messages={side} agents={[me, rev]} onClose={() => {}} />);
    for (const id of ["a1", "r1", "a2"]) {
      expect(row(id).querySelector(".channel-who .who-face")).not.toBeNull();
      expect(row(id).classList.contains("cont")).toBe(false);
    }
    expect(row("r2").classList.contains("cont")).toBe(true);
  });

  it("leaves a desktop's name lines as they were", () => {
    phone = false;
    render(<PeekRoom peerId="rev" self={me} messages={side} agents={[me, rev]} onClose={() => {}} />);
    expect(host.querySelector(".who-face")).toBeNull();
    expect(row("r1").querySelector(".channel-who")!.textContent).toBe("리뷰어");
  });

  it("marks the working row as the face's one place in a 1:1 chat", () => {
    phone = true;
    const done: ChatMessage = { id: "d1", role: "assistant", from: "a", ts: 5, text: "고쳤어요." };
    render(
      <ChatThread
        messages={[{ id: "u1", role: "user", from: "user", ts: 0, text: "고쳐 줘." }, done]}
        agents={[me, rev]}
        selected="a"
        selectedKind="agent"
        currentAgent={me}
        streaming
        stick
        onStick={() => {}}
        onSelectAgent={() => {}}
        onReply={() => {}}
      />,
    );
    const now = host.querySelectorAll(".row.them.face-now");
    expect(now).toHaveLength(1);
    expect(now[0].closest("[data-typing-slot]")).not.toBeNull();
    expect(row("d1").classList.contains("face-now")).toBe(false);
  });
});
