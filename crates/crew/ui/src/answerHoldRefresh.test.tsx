/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { ChatThread } from "./components/ChatThread";
import { LocaleProvider } from "./LocaleContext";
import type { ChatMessage } from "./types";
import { useCrew } from "./useCrew";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

type Mode = "undo" | "send" | "went" | "fail";

let rows: ChatMessage[] = [];
let mode: Mode = "undo";
let pages = 0;
let delayList = false;
let listStarted = 0;
let listDone = 0;
const listTimers: number[] = [];
let crew: ReturnType<typeof useCrew>;
let root: Root | undefined;

const bot = {
  id: "impl",
  name: "설계자",
  status: "idle",
  cmd: ["claude"],
  cwd: "/tmp",
  routines: [],
  last_ts: 1,
  preview: "",
};

const question = {
  question: "어느 쪽?",
  options: [{ id: "b", label: "새로 짜기" }],
  selected: ["b"],
};

function held(): ChatMessage {
  return {
    id: "m1",
    role: "assistant",
    from: "impl",
    ts: 1,
    text: "",
    choice: {
      id: "ask-1",
      state: "answered",
      delivery: "held",
      held_until: Date.now() + 8000,
      hold_ms: 10000,
      questions: [question],
    },
  };
}

function opened(): ChatMessage {
  return {
    id: "m1",
    role: "assistant",
    from: "impl",
    ts: 1,
    text: "",
    choice: {
      id: "ask-1",
      state: "pending",
      questions: [{ question: "어느 쪽?", options: [{ id: "b", label: "새로 짜기" }] }],
    },
  };
}

function sent(): ChatMessage {
  return {
    id: "m1",
    role: "assistant",
    from: "impl",
    ts: 1,
    text: "",
    choice: {
      id: "ask-1",
      state: "answered",
      delivery: "read",
      questions: [question],
    },
  };
}

function Room() {
  crew = useCrew();
  const agent = crew.agents.find((a) => a.id === "impl") ?? null;
  return (
    <ChatThread
      messages={crew.messages}
      agents={crew.agents}
      selected={crew.selected}
      selectedKind={crew.selectedKind}
      currentAgent={agent}
      stick={false}
      onStick={() => {}}
      onAnswerChoice={() => undefined}
      onUndoAnswer={(agentId, messageId) => crew.undoAnswer(agentId, messageId)}
      onSendHeldNow={(agentId, messageId) => crew.sendHeldNow(agentId, messageId)}
      onSnooze={(agentId, messageId, until, when) => crew.snoozeChoice(agentId, messageId, until, when)}
      onHandOff={(agentId, messageId, to, note) => crew.handOffChoice(agentId, messageId, to, note)}
    />
  );
}

const wait = (ms: number) => act(async () => new Promise((done) => setTimeout(done, ms)));

const undoBtn = () =>
  [...document.querySelectorAll<HTMLButtonElement>(".choice-status-btn")].find((b) => b.textContent === "수정");

const sendBtn = () =>
  [...document.querySelectorAll<HTMLButtonElement>(".choice-status-btn")].find((b) => b.textContent === "바로 보내기");

const errors = () =>
  crew.islands.flatMap((n) => ("text" in n && n.kind === "error" ? [n.text] : []));

beforeEach(async () => {
  rows = [held()];
  mode = "undo";
  pages = 0;
  delayList = false;
  listStarted = 0;
  listDone = 0;
  listTimers.splice(0).forEach((id) => window.clearTimeout(id));
  localStorage.clear();
  localStorage.setItem("crew.locale", "ko");
  localStorage.setItem("crew.last-chat", "impl");
  if (typeof window.matchMedia !== "function") {
    window.matchMedia = ((query: string) => ({
      matches: false,
      media: query,
      addEventListener() {},
      removeEventListener() {},
      addListener() {},
      removeListener() {},
      dispatchEvent() {
        return false;
      },
    })) as typeof window.matchMedia;
  }
  mockWindows("main");
  mockIPC((cmd, args) => {
    const a = (args ?? {}) as Record<string, unknown>;
    switch (cmd) {
      case "daemon_ping":
        return 1;
      case "list_agents":
        if (!delayList) return [bot];
        listStarted += 1;
        return new Promise((resolve) => {
          listTimers.push(window.setTimeout(() => {
            listDone += 1;
            resolve([{ ...bot, asking: true }]);
          }, 400));
        });
      case "list_groups":
        return [];
      case "get_messages_page":
        pages += 1;
        return { messages: rows, start: 0, total: rows.length, rev: String(pages) };
      case "get_read_marks":
        return {};
      case "list_archived_groups":
        return [];
      case "get_notify_prefs":
        return { enabled: false, leadOnly: false };
      case "plan_usage":
        return [];
      case "remote_list":
        return [];
      case "undo_answer":
        if (mode === "went") {
          rows = [sent()];
          throw new Error("the answer already went");
        }
        if (mode === "fail") throw new Error("disk full");
        rows = [opened()];
        return null;
      case "send_held_now":
        rows = [sent()];
        return null;
      default:
        void a;
        return null;
    }
  }, { shouldMockEvents: true });
  const host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => root!.render(<LocaleProvider><Room /></LocaleProvider>));
  await wait(80);
});

afterEach(() => {
  listTimers.splice(0).forEach((id) => window.clearTimeout(id));
  act(() => root?.unmount());
  root = undefined;
  document.body.innerHTML = "";
});

describe("a held answer taken back while the bot is idle", () => {
  it("opens the card without waiting for the 2s poll", async () => {
    expect(document.querySelector(".choice-card.is-pending")).toBeNull();
    const before = pages;
    delayList = true;
    const btn = undoBtn();
    expect(btn).toBeTruthy();
    await act(async () => {
      btn!.click();
      await new Promise((done) => setTimeout(done, 40));
    });
    expect(document.querySelector(".choice-card.is-pending")).toBeTruthy();
    expect(pages).toBeGreaterThan(before);
    expect(listStarted).toBeGreaterThan(listDone);
    expect(errors()).toEqual([]);
  });

  it("reads the card again when the answer already went, and says nothing", async () => {
    mode = "went";
    const before = pages;
    await act(async () => {
      undoBtn()!.click();
      await new Promise((done) => setTimeout(done, 40));
    });
    expect(document.body.textContent).toContain("설계자에게 전달했어요.");
    expect(document.body.textContent).not.toContain("답변을 전달할게요");
    expect(pages).toBeGreaterThan(before);
    expect(errors()).toEqual([]);
  });

  it("says a different failure and turns 수정 back on", async () => {
    mode = "fail";
    const before = pages;
    await act(async () => {
      undoBtn()!.click();
      await new Promise((done) => setTimeout(done, 40));
    });
    expect(document.body.textContent).toContain("답변을 전달할게요");
    expect(undoBtn()!.disabled).toBe(false);
    expect(errors()).toEqual(["disk full"]);
    expect(pages).toBe(before);
  });

  it("sends the held answer now without waiting for the poll", async () => {
    const before = pages;
    await act(async () => {
      sendBtn()!.click();
      await new Promise((done) => setTimeout(done, 40));
    });
    expect(document.body.textContent).toContain("설계자에게 전달했어요.");
    expect(pages).toBeGreaterThan(before);
  });
});
