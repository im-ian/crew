/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { sendWaits, withUnaccepted, type HeldSend } from "../sendGate";
import type { AgentInfo, ChatMessage } from "../types";
import { ChatThread } from "./ChatThread";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  const value = { locale: "ko", t };
  return { useLocale: () => value, useT: () => t };
});

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async () => null),
  convertFileSrc: (path: string) => `asset://localhost${encodeURI(path)}`,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

beforeEach(() => {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});

afterEach(() => {
  act(() => root?.unmount());
  document.body.innerHTML = "";
});

const bot = (status: AgentInfo["status"]) =>
  ({ id: "writer", name: "writer", cli: "claude", status, cmd: [], cwd: "", routines: [] }) as unknown as AgentInfo;

function draw(agent: AgentInfo, messages: ChatMessage[]) {
  act(() =>
    root!.render(
      <ChatThread
        messages={messages}
        agents={[agent]}
        selected="writer"
        selectedKind="agent"
        currentAgent={agent}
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

/** Long enough that the thread mounts its history as a measured window. */
const history: ChatMessage[] = Array.from({ length: 100 }, (_, i) => ({
  id: `h${i}`,
  role: i % 2 ? "assistant" : "user",
  from: i % 2 ? "writer" : "user",
  ts: i + 1,
  text: `줄 ${i}`,
}));

const TEXT = "하나 더 봐 줘";
const send = (status: AgentInfo["status"], steer = false): HeldSend => ({
  id: "u-500-1-ab",
  agent: "writer",
  text: TEXT,
  at: 500,
  wait: sendWaits(status, steer),
});
const daemonRow = (queued: boolean): ChatMessage => ({
  id: "u-500-1-ab",
  role: "user",
  from: "user",
  ts: 501,
  text: TEXT,
  ...(queued ? { queued: true } : {}),
});

/** The slot that draws the sent line, and the only one. */
function slot(): HTMLElement {
  const all = [...host!.querySelectorAll<HTMLElement>(".msg-slot")].filter((s) => s.textContent?.includes(TEXT));
  expect(all).toHaveLength(1);
  return all[0];
}

describe("a line sent to a bot in a turn", () => {
  it("waits only while the bot is in a turn and the send does not cut in", () => {
    expect(sendWaits("working", false)).toBe(true);
    expect(sendWaits("working", true)).toBe(false);
    expect(sendWaits("idle", false)).toBe(false);
    expect(sendWaits("blocked", false)).toBe(false);
    expect(sendWaits(undefined, false)).toBe(false);
  });

  it("is drawn under the reply from the first frame, and the queued row lands on the same node", () => {
    const working = bot("working");
    draw(working, withUnaccepted(history, [send("working")]));
    const sending = slot();
    // With the waiting lines, outside the history's window: where the queued
    // row goes, so it does not jump there (or blink, unmounted and mounted).
    expect(sending.classList.contains("pin-bottom")).toBe(true);
    expect(sending.closest(".thread-window")).toBeNull();

    draw(working, withUnaccepted([...history, daemonRow(true)], [send("working")]));
    expect(slot()).toBe(sending);
    expect(sending.isConnected).toBe(true);
  });

  it("stays in a short chat's history, pinned from the start", () => {
    const working = bot("working");
    const short = history.slice(0, 4);
    draw(working, withUnaccepted(short, [send("working")]));
    const sending = slot();
    expect(sending.classList.contains("pin-bottom")).toBe(true);
    draw(working, withUnaccepted([...short, daemonRow(true)], [send("working")]));
    expect(slot()).toBe(sending);
    expect(sending.classList.contains("pin-bottom")).toBe(true);
  });

  it("is drawn in the history for an idle bot, which takes it at once", () => {
    const idle = bot("idle");
    draw(idle, withUnaccepted(history, [send("idle")]));
    const sending = slot();
    expect(sending.classList.contains("pin-bottom")).toBe(false);
    expect(sending.closest(".thread-window")).not.toBeNull();
    draw(idle, withUnaccepted([...history, daemonRow(false)], [send("idle")]));
    expect(slot()).toBe(sending);
  });
});
