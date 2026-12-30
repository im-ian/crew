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

let rows: ChatMessage[] = [];
let pages = 0;
/** Cancel, send and edit requests, each answered when the test says so. */
let calls: { cmd: string; ok: () => void; no: (why: string) => void }[] = [];
let crew: ReturnType<typeof useCrew>;
let root: Root | undefined;

const line: ChatMessage = { id: "q1", role: "user", from: "user", ts: 2, text: "이것도 봐 줘", queued: true };

function Room() {
  crew = useCrew();
  return (
    <ChatThread
      messages={crew.messages}
      agents={crew.agents}
      selected={crew.selected}
      selectedKind={crew.selectedKind}
      currentAgent={crew.agents[0] ?? null}
      stick={false}
      onStick={() => {}}
      queueActs={crew.queueActs}
      onCancelQueued={(id) => void crew.cancelQueued(id)}
      onSendQueued={(id) => void crew.sendQueued(id)}
      onEditQueued={() => {}}
    />
  );
}

const wait = (ms = 60) => act(async () => new Promise((done) => setTimeout(done, ms)));
const buttons = () => [...document.querySelectorAll<HTMLButtonElement>(".queue-wait button")];
const press = async (label: string) => {
  const button = buttons().find((b) => b.textContent === label);
  expect(button, label).toBeTruthy();
  act(() => button!.click());
  await wait();
};
const status = () => document.querySelector(".queue-wait-text")?.textContent;
const toasts = () => crew.islands.flatMap((n) => ("text" in n ? [n.text] : []));

beforeEach(async () => {
  rows = [line];
  calls = [];
  localStorage.clear();
  localStorage.setItem("crew.locale", "ko");
  localStorage.setItem("crew.last-chat", "impl");
  mockWindows("main");
  mockIPC((cmd) => {
    switch (cmd) {
      case "daemon_ping": return 1;
      case "list_agents":
        return [{ id: "impl", name: "impl", status: "working", cmd: ["claude"], cwd: "/tmp", routines: [], last_ts: 1, preview: "" }];
      case "get_messages_page":
        return { messages: rows, start: 0, total: rows.length, rev: String(++pages) };
      case "cancel_queued":
      case "send_queued":
      case "edit_queued":
        return new Promise((done, reject) => calls.push({ cmd, ok: () => done(null), no: (why) => reject(why) }));
      case "list_groups":
      case "list_archived_groups":
      case "plan_usage":
      case "remote_list": return [];
      case "get_read_marks": return {};
      case "get_notify_prefs": return { enabled: false, leadOnly: false };
      default: return null;
    }
  }, { shouldMockEvents: true });
  const host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => root!.render(<LocaleProvider><Room /></LocaleProvider>));
  await wait(150);
});

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  document.body.innerHTML = "";
});

describe("a waiting line's actions", () => {
  it("shows the cancel was pressed before the daemon answers", async () => {
    await press("취소");
    expect(status()).toBe("취소하고 있어요.");
    expect(buttons()).toHaveLength(0);
    expect(calls).toHaveLength(1);
    rows = [];
    await act(async () => calls[0].ok());
    await wait();
    expect(document.querySelector(".queue-wait")).toBeNull();
    expect(toasts()).toEqual([]);
  });

  it("gives the buttons back when the cancel fails", async () => {
    await press("취소");
    await act(async () => calls[0].no("disk full"));
    await wait();
    expect(status()).toBe("대기 중");
    expect(toasts()).toContain("disk full");
    await press("취소");
    expect(calls).toHaveLength(2);
  });

  it("says it is too late when the bot already has the line", async () => {
    await press("취소");
    rows = [{ ...line, queued: false }];
    await act(async () => calls[0].no("that message is no longer waiting"));
    await wait();
    expect(toasts()).toContain("이미 봇에게 전달해서 취소할 수 없어요.");
    expect(document.querySelector(".queue-wait")).toBeNull();
  });

  it("shows send now was pressed", async () => {
    await press("바로전송");
    expect(status()).toBe("보내고 있어요.");
    expect(buttons()).toHaveLength(0);
    rows = [{ ...line, queued: false }];
    await act(async () => calls[0].ok());
    await wait();
    expect(document.querySelector(".queue-wait")).toBeNull();
  });

  it("shows an edit is being saved", async () => {
    let saved: Promise<unknown> = Promise.resolve();
    act(() => void (saved = crew.editQueued("q1", "고친 글")));
    await wait();
    expect(status()).toBe("수정하고 있어요.");
    await act(async () => calls[0].ok());
    await act(async () => void (await saved));
    await wait();
    expect(status()).toBe("대기 중");
  });
});
