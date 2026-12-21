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

const agent = (id: string, name: string, status: string) =>
  ({ id, name, cli: "claude", status, cmd: [], cwd: "", routines: [] }) as unknown as AgentInfo;
const hi: ChatMessage = { id: "u1", role: "user", from: "user", ts: 0, text: "리뷰어랑 마무리해 줘." };
const tell: ChatMessage = { id: "t1", role: "system", from: "rev", kind: "received", ts: 1, text: "[crew from:rev]\n리뷰 항목을 고쳐 주세요." };
const working: ChatMessage = { id: "w1", role: "assistant", from: "a", peer: "rev", ts: 2, text: "항목 1을 고쳤어요.\n\nSidebar.tsx를 읽고 있어요." };

function draw(status: string, onPeek?: (peer: string) => void, messages = [hi, tell, working]) {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  const me = agent("a", "구현", status);
  act(() =>
    root.render(
      <ChatThread
        messages={messages}
        agents={[me, agent("rev", "리뷰어", "idle")]}
        selected="a"
        selectedKind="agent"
        currentAgent={me}
        streaming={status === "working"}
        stick
        onStick={() => {}}
        onSelectAgent={() => {}}
        onReply={() => {}}
        onPeek={onPeek}
      />,
    ),
  );
}

const balloon = () => host.querySelector<HTMLButtonElement>(".bubble.asked");

describe("work another bot asked for", () => {
  it("is a grey wait balloon beside the bot that says whose request it is", () => {
    const peek = vi.fn();
    draw("working", peek);
    expect(balloon()?.textContent).toBe("리뷰어의 요청으로 작업하고 있어요");
    expect(balloon()?.closest(".row.them")?.querySelector(".msg-avatar")).not.toBeNull();
    // It is the bot's only wait balloon: no second row of dots under it.
    expect(host.querySelector(".bubble.streaming")).toBeNull();
    expect(balloon()?.querySelector(".wait-dots")).not.toBeNull();
    // The newest line stays out of the balloon.
    expect(balloon()?.textContent).not.toContain("Sidebar.tsx");
    act(() => balloon()?.click());
    expect(peek).toHaveBeenCalledWith("rev", ["t1", "w1"]);
  });

  it("shows the bot once: on the wait balloon, not again on its answer above", () => {
    const answer: ChatMessage = { id: "r1", role: "assistant", from: "a", ts: 0.5, text: "접기 기능을 올렸어요." };
    // A hidden face leaves an empty `.msg-avatar` that keeps the column; a
    // drawn one is the Avatar.
    const faces = () => [...host.querySelectorAll(".msg-avatar.avatar")];
    draw("working", undefined, [hi, answer, tell, working]);
    expect(faces()).toHaveLength(1);
    expect(faces()[0].closest(".asked-row")).not.toBeNull();
    act(() => root.unmount());
    document.body.innerHTML = "";
    // Done: the balloon goes and the face is back on the latest answer.
    draw("idle", undefined, [hi, answer, tell, working]);
    expect(balloon()).toBeNull();
    expect(faces()).toHaveLength(1);
    expect(faces()[0].closest(".msg-slot")?.textContent).toContain("접기 기능을 올렸어요.");
  });

  it("goes once the bot is done", () => {
    draw("idle");
    expect(balloon()).toBeNull();
  });
});
