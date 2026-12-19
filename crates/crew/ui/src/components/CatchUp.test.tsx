/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, ChatMessage } from "../types";
import { CATCH_UP_MS } from "../readCursors";
import { ChatThread } from "./ChatThread";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

window.matchMedia = ((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} })) as never;
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const agent: AgentInfo = {
  id: "a",
  name: "구현",
  status: "idle",
  cmd: ["cat"],
  cwd: "/tmp",
  routines: [],
};
const READ = Date.now() - CATCH_UP_MS - 60_000;

function msg(id: string, role: "user" | "assistant", ts: number): ChatMessage {
  return { id, role, from: role === "user" ? "user" : "a", text: id, ts };
}

function mount(messages: ChatMessage[], onAsk: (t: string) => void) {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  const view = (list: ChatMessage[]) =>
    root.render(
      
        <ChatThread
          messages={list}
          agents={[agent]}
          selected="a"
          selectedKind="agent"
          currentAgent={agent}
          stick
          onStick={() => {}}
          openedRead={{ key: "agent:a", ts: READ }}
          onAsk={onAsk}
        />
      ,
    );
  act(() => view(messages));
  return { host, view, root };
}

afterEach(() => {
  document.body.innerHTML = "";
});

describe("요약하기 button", () => {
  it("shows after a long absence and sends a summary request once", () => {
    const onAsk = vi.fn();
    const { host } = mount(
      [msg("old", "assistant", READ - 10), msg("new", "assistant", READ + 10)],
      onAsk,
    );
    const btn = host.querySelector<HTMLButtonElement>(".jump-summary.is-on");
    expect(btn).not.toBeNull();
    act(() => btn!.click());
    expect(onAsk).toHaveBeenCalledTimes(1);
    expect(onAsk.mock.calls[0][0]).toMatch(/마지막으로 확인한 뒤\(.+\)부터 지금까지의 내용을 짧게 요약해 줘\./);
    expect(host.querySelector(".jump-summary.is-on")).toBeNull();
  });

  it("comes back when the send was not taken, and a second tap sends once", async () => {
    let finish: (v: boolean) => void = () => {};
    const onAsk = vi.fn(() => new Promise<boolean>((r) => (finish = r)));
    const { host } = mount([msg("old", "assistant", READ - 10), msg("new", "assistant", READ + 10)], onAsk);
    const btn = host.querySelector<HTMLButtonElement>(".jump-summary.is-on")!;
    act(() => btn.click());
    expect(host.querySelector(".jump-summary.is-on")).toBeNull();
    await act(async () => finish(false));
    expect(host.querySelector(".jump-summary.is-on")).not.toBeNull();
    expect(onAsk).toHaveBeenCalledTimes(1);
  });

  it("goes when the reader writes to the bot", () => {
    const onAsk = vi.fn();
    const base = [msg("old", "assistant", READ - 10), msg("new", "assistant", READ + 10)];
    const { host, view } = mount(base, onAsk);
    expect(host.querySelector(".jump-summary.is-on")).not.toBeNull();
    act(() => view([...base, msg("me", "user", Date.now())]));
    expect(host.querySelector(".jump-summary.is-on")).toBeNull();
  });

  it("stays away without news from the bot", () => {
    const { host } = mount([msg("old", "assistant", READ - 10)], vi.fn());
    expect(host.querySelector(".jump-summary.is-on")).toBeNull();
  });
});
