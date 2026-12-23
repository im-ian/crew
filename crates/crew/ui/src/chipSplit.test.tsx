/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { LocaleProvider } from "./LocaleContext";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

class Quiet {
  observe() {}
  unobserve() {}
  disconnect() {}
}
for (const name of ["ResizeObserver", "IntersectionObserver"]) {
  if (!(name in globalThis)) (globalThis as Record<string, unknown>)[name] = Quiet;
}

let phone = false;
/** Commands the window asked the daemon, in order. */
let asked: [string, Record<string, unknown>][] = [];
let lead: string | undefined = "impl";
let root: Root | undefined;
let host: HTMLDivElement | undefined;

const agent = (id: string, name: string, over: object = {}) => ({
  id, name, status: "idle", cmd: ["claude"], cwd: "/tmp", routines: [], last_ts: 1, preview: "", ...over,
});
let agents: ReturnType<typeof agent>[] = [];
const groups = () => [{ id: "g", name: "Crew", collapsed: false, items: ["agent:impl", "agent:review", "agent:design"], lead }];
const rows: Record<string, { id: string; role: string; from: string; ts: number; text: string }[]> = {
  impl: [{ id: "m1", role: "assistant", from: "impl", ts: 1, text: "대표의 말" }],
  review: [{ id: "r1", role: "assistant", from: "review", ts: 2, text: "리뷰어의 말" }],
  design: [{ id: "d1", role: "assistant", from: "design", ts: 3, text: "디자이너의 말" }],
};

beforeEach(() => {
  phone = false;
  asked = [];
  lead = "impl";
  localStorage.clear();
  localStorage.setItem("crew.locale", "ko");
  localStorage.setItem("crew.last-chat", "impl");
  agents = [agent("impl", "구현", { waiting_on: ["review", "design"] }), agent("review", "리뷰어"), agent("design", "디자이너")];
  window.matchMedia = ((q: string) => ({
    matches: phone && q.includes("max-width: 640px"),
    media: q,
    addEventListener() {},
    removeEventListener() {},
  })) as unknown as typeof window.matchMedia;
  mockWindows("main");
  mockIPC((cmd, args) => {
    const a = (args ?? {}) as Record<string, unknown>;
    asked.push([cmd, a]);
    switch (cmd) {
      case "daemon_ping": return 1;
      case "list_agents": return agents;
      case "list_groups": return groups();
      case "get_messages": return rows[String(a.agent)] ?? [];
      case "get_messages_page": {
        const all = rows[String(a.agent)] ?? [];
        return { messages: all, start: 0, total: all.length };
      }
      case "get_read_marks": return {};
      case "list_archived_groups": return [];
      case "get_notify_prefs": return { enabled: false, leadOnly: false };
      case "plan_usage": return [];
      case "remote_list": return [];
      default: return null;
    }
  }, { shouldMockEvents: true });
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  document.body.innerHTML = "";
});

const settle = async (ms = 50) => act(async () => new Promise((done) => setTimeout(done, ms)));
async function open() {
  host = document.createElement("div");
  host.id = "root";
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => root!.render(<LocaleProvider><App /></LocaleProvider>));
  await settle(200);
}
const chip = (id: string) => document.querySelector<HTMLButtonElement>(`button.wait-chip[data-id="${id}"]`);

const press = async (el: Element | null | undefined) => {
  if (!el) throw new Error("nothing to press");
  // Apart, as a browser sends them: the window draws between the two.
  await act(async () => {
    el.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
  });
  await act(async () => {
    (el as HTMLElement).click();
  });
  await settle();
};
const panes = () => [...document.querySelectorAll<HTMLElement>(".split-pane")];
const names = () => panes().map((p) => p.querySelector(".who-btn")?.textContent ?? "");
/** The chip in the header of the pane that shows `bot`. */
const chipIn = (slot: number, id: string) => panes()[slot]?.querySelector<HTMLButtonElement>(`button.wait-chip[data-id="${id}"]`);
const chatSplit = () => document.querySelector<HTMLElement>(".chat-split")!;
const composerSlot = () => chatSplit().dataset.open;

describe("a waited-on chip in the lead's header", () => {
  it("opens that bot beside the lead, which keeps the left half and the composer", async () => {
    await open();
    expect(chip("review")?.getAttribute("aria-label")).toBe("리뷰어 기다리는 중. 누르면 오른쪽에 열어요");
    await press(chip("review"));
    expect(names()).toEqual(["구현", "리뷰어"]);
    expect(chatSplit().dataset.dir).toBe("row");
    expect(composerSlot()).toBe("0");
    expect(panes()[1].textContent).toContain("리뷰어의 말");
    // Its half is not the open chat, so it is not read, as in any split.
    expect(asked.some(([cmd, a]) => cmd === "mark_read" && String(a.key).includes("review"))).toBe(false);
    // A click on the right half moves the composer there, as in any split.
    await press(panes()[1]);
    expect(composerSlot()).toBe("1");
  });

  it("replaces only the other half when already split, keeping the lead's half and the direction", async () => {
    await open();
    await press(chip("review"));
    await press(chipIn(0, "design"));
    expect(names()).toEqual(["구현", "디자이너"]);
    expect(chatSplit().dataset.dir).toBe("row");
    expect(composerSlot()).toBe("0");
    // Already beside: the keys go there.
    await press(chipIn(0, "design"));
    expect(names()).toEqual(["구현", "디자이너"]);
    expect(composerSlot()).toBe("1");
    // From the lead's header while the other half has the keys: back to the lead's side, and replaced.
    await press(chipIn(0, "review"));
    expect(names()).toEqual(["구현", "리뷰어"]);
    expect(composerSlot()).toBe("0");
  });

  it("keeps the right chat when the wait ends and the chips go", async () => {
    await open();
    await press(chip("review"));
    agents = agents.map((a) => (a.id === "impl" ? agent("impl", "구현") : a));
    // The next list poll (2 s idle), then the chips' fold.
    await vi.waitFor(async () => {
      await settle(100);
      expect(document.querySelector("button.wait-chip")).toBeNull();
    }, { timeout: 8_000, interval: 100 });
    expect(names()).toEqual(["구현", "리뷰어"]);
  }, 15_000);

  it("leaves the lead's chat alone when the right half is closed", async () => {
    await open();
    await press(chip("review"));
    const thread = panes()[0].querySelector(".thread");
    await press(panes()[1].querySelector('button[aria-label="이 칸 닫기"]'));
    expect(panes()).toHaveLength(1);
    expect(names()).toEqual(["구현"]);
    // The same thread, not a new one: its scroll is where it was.
    expect(document.querySelector(".thread")).toBe(thread);
  });

  it("switches to that bot's chat where the header's bot is not a lead", async () => {
    lead = undefined;
    await open();
    expect(chip("review")?.getAttribute("aria-label")).toBe("리뷰어 기다리는 중. 누르면 그 봇 채팅으로 가요");
    await press(chip("review"));
    expect(names()).toEqual(["리뷰어"]);
  });

  it("switches to that bot's chat on a phone", async () => {
    phone = true;
    await open();
    expect(chip("review")?.getAttribute("aria-label")).toBe("리뷰어 기다리는 중. 누르면 그 봇 채팅으로 가요");
    await press(chip("review"));
    expect(names()).toEqual(["리뷰어"]);
  });
});
