/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { LocaleProvider } from "./LocaleContext";
import { useCrew } from "./useCrew";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

/** The open chat's rows as the daemon has them, and what it says it removed. */
let rows: { id: string; role: string; from: string; ts: number; text: string }[] = [];
let cut = 0;
let asked: Record<string, unknown>[] = [];
/** Holds back the next page of rows until called. */
let release: (() => void) | null = null;
let hold = false;
/** Fails the next page of rows: the held one when `release` is called. */
let fail = false;
let crew: ReturnType<typeof useCrew>;
let root: Root | undefined;

const row = (id: string, ts: number) => ({ id, role: "assistant", from: "impl", ts, text: id });

function Probe() {
  crew = useCrew();
  return null;
}

const settle = async (ms = 50) => act(async () => new Promise((done) => setTimeout(done, ms)));
const ids = () => crew.messages.map((m) => m.id);
const said = () => crew.islands.map((n) => ("text" in n ? n.text : ""));

beforeEach(async () => {
  rows = [row("old", 100), row("mid", 200), row("new", 300)];
  cut = 0;
  asked = [];
  hold = false;
  fail = false;
  release = null;
  localStorage.clear();
  localStorage.setItem("crew.locale", "ko");
  localStorage.setItem("crew.last-chat", "impl");
  mockWindows("main");
  mockIPC((cmd, args) => {
    const a = (args ?? {}) as Record<string, unknown>;
    switch (cmd) {
      case "daemon_ping": return 1;
      case "list_agents": return [{ id: "impl", name: "impl", status: "idle", cmd: ["claude"], cwd: "/tmp", routines: [], last_ts: 1, preview: "" }];
      case "list_groups": return [];
      case "get_messages_page": {
        asked.push(a);
        // As the daemon pages: the last `tail`, or from `start`, up to `end`.
        const end = Math.min(Number(a.end ?? rows.length), rows.length);
        const from = Math.min(Number(a.start ?? rows.length), Math.max(0, rows.length - Number(a.tail)));
        const at = rows.findIndex((m) => m.id === a.need);
        const start = Math.min(at < 0 ? from : Math.min(from, at), end);
        const page = { messages: rows.slice(start, end), start, total: rows.length, ...(cut ? { cut } : {}) };
        const broken = fail;
        fail = false;
        if (!hold) {
          if (broken) throw new Error("no daemon");
          return page;
        }
        hold = false;
        return new Promise((done, reject) => (release = () => (broken ? reject(new Error("no daemon")) : done(page))));
      }
      case "get_read_marks": return {};
      case "list_archived_groups": return [];
      case "get_notify_prefs": return { enabled: false, leadOnly: false };
      case "plan_usage": return [];
      case "remote_list": return [];
      default: return null;
    }
  }, { shouldMockEvents: true });
  const host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => root!.render(<LocaleProvider><Probe /></LocaleProvider>));
  await settle(200);
});

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  document.body.innerHTML = "";
});

describe("a chat the retention setting removed rows from", () => {
  it("is taken again instead of merged onto the rows held", async () => {
    expect(ids()).toEqual(["old", "mid", "new"]);
    rows = [row("mid", 200), row("new", 300), row("newer", 400)];
    cut = 150;
    asked = [];
    await act(async () => crew.selectAgent("impl"));
    await settle();
    expect(ids()).toEqual(["mid", "new", "newer"]);
    // Asked from the end, with no index from before the removal.
    expect(asked.some((a) => a.start === undefined || a.start === null)).toBe(true);
  });

  it("says a jump's line was deleted and goes back to the newest", async () => {
    rows = [row("new", 300)];
    cut = 250;
    await act(async () => crew.selectAgent("impl", "old"));
    await settle(200);
    expect(ids()).toEqual(["new"]);
    expect(said()).toEqual(["그 메시지는 이미 지워졌어요."]);
    expect(crew.highlightId).toBeNull();
    expect(crew.stick).toBe(true);
  });

  it("says so as well for a line removed before the window last looked", async () => {
    rows = [row("new", 300)];
    cut = 250;
    await act(async () => crew.selectAgent("impl"));
    await settle();
    await act(async () => crew.selectAgent("impl", "old"));
    await settle(200);
    expect(said()).toEqual(["그 메시지는 이미 지워졌어요."]);
    expect(crew.highlightId).toBeNull();
  });

  it("says nothing for a jump to a line that is still there", async () => {
    cut = 50;
    await act(async () => crew.selectAgent("impl", "mid"));
    await settle(200);
    expect(said()).toEqual([]);
  });

  it("says so for a line that was taken back, with nothing removed by age", async () => {
    await act(async () => crew.selectAgent("impl", "gone"));
    await settle(200);
    expect(said()).toEqual(["그 메시지는 이미 지워졌어요."]);
    expect(crew.highlightId).toBeNull();
  });
});

describe("a jump while older rows are on their way", () => {
  it("goes on to its row once they are in", async () => {
    // Enough rows that the chat opens on the newest page only.
    rows = Array.from({ length: 500 }, (_, i) => row(`r${i}`, i + 1));
    await act(async () => crew.selectAgent("impl"));
    await settle(200);
    expect(ids()).not.toContain("r0");
    hold = true;
    await act(async () => crew.loadOlder());
    await settle();
    await act(async () => crew.selectAgent("impl", "r0"));
    await settle(200);
    expect(ids()).not.toContain("r0");
    await act(async () => release!());
    await settle(200);
    expect(ids()).toContain("r0");
    expect(said()).toEqual([]);
  });
});

describe("a jump whose rows cannot be loaded", () => {
  /** Enough rows that the chat opens on the newest page only. */
  const long = async () => {
    rows = Array.from({ length: 500 }, (_, i) => row(`r${i}`, i + 1));
    await act(async () => crew.selectAgent("impl"));
    await settle(200);
    expect(ids()).not.toContain("r0");
  };

  it("is given up and says so", async () => {
    await long();
    fail = true;
    await act(async () => crew.highlightMessage("r0"));
    await settle(200);
    expect(crew.highlightId).toBeNull();
    expect(said()).toEqual(["메시지를 불러오지 못했어요."]);
  });

  it("leaves a jump started since alone", async () => {
    await long();
    hold = true;
    fail = true;
    await act(async () => crew.highlightMessage("r0"));
    await settle();
    await act(async () => crew.highlightMessage("r1"));
    await act(async () => release!());
    await settle(200);
    expect(crew.highlightId).toBe("r1");
    expect(ids()).toContain("r1");
    expect(said()).toEqual([]);
  });

  it("says nothing once the reader is in another chat", async () => {
    await long();
    hold = true;
    fail = true;
    await act(async () => crew.highlightMessage("r0"));
    await settle();
    await act(async () => crew.selectAgent("other"));
    await act(async () => release!());
    await settle(200);
    expect(said()).toEqual([]);
  });
});
