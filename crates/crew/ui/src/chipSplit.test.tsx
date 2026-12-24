/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { emit } from "@tauri-apps/api/event";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { LocaleProvider } from "./LocaleContext";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// The whole app is mounted: seconds on a busy machine, past the default limit.
vi.setConfig({ testTimeout: 30_000 });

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
  vi.restoreAllMocks();
});

/** How wide the chat is, the panel beside it taken off. */
function chatWidth(px: number) {
  const real = Element.prototype.getBoundingClientRect;
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    const chat = this.classList.contains("thread-wrap") || this.classList.contains("is-split");
    return chat ? ({ x: 0, y: 0, top: 0, left: 0, right: px, bottom: 600, width: px, height: 600 } as DOMRect) : real.call(this);
  });
}
const groupButton = () => panes()[0].querySelector<HTMLButtonElement>('button[title="그룹 봇 보기"]');
const groupPane = () => document.querySelector(".lead-pane");
const closeRight = () => press(panes()[1].querySelector('button[aria-label="이 칸 닫기"]'));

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
    expect(chip("review")?.getAttribute("aria-label")).toBe("리뷰어 기다리는 중. 누르면 오른쪽에 열어요.");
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
    expect(chip("review")?.getAttribute("aria-label")).toBe("리뷰어 기다리는 중. 누르면 그 봇 채팅으로 가요.");
    await press(chip("review"));
    expect(names()).toEqual(["리뷰어"]);
  });

  it("switches to that bot's chat on a phone", async () => {
    phone = true;
    await open();
    expect(chip("review")?.getAttribute("aria-label")).toBe("리뷰어 기다리는 중. 누르면 그 봇 채팅으로 가요.");
    await press(chip("review"));
    expect(names()).toEqual(["리뷰어"]);
  });
});

describe("a chip's split where the halves would be too narrow", () => {
  it("puts the group pane away, and brings it back when the split closes", async () => {
    await open();
    await press(groupButton());
    expect(groupPane()).not.toBeNull();
    // 500px of chat beside the pane is two halves under 280.
    chatWidth(500);
    await press(chip("review"));
    expect(names()).toEqual(["구현", "리뷰어"]);
    expect(groupPane()).toBeNull();
    await closeRight();
    expect(groupPane()).not.toBeNull();
  });

  it("leaves the pane where both halves have room", async () => {
    await open();
    await press(groupButton());
    chatWidth(600);
    await press(chip("review"));
    expect(names()).toEqual(["구현", "리뷰어"]);
    expect(groupPane()).not.toBeNull();
  });

  it("does not bring back a pane the user opened or closed in between", async () => {
    await open();
    await press(groupButton());
    chatWidth(500);
    await press(chip("review"));
    await press(groupButton());
    expect(groupPane()).not.toBeNull();
    await press(groupButton());
    await closeRight();
    expect(groupPane()).toBeNull();
  });

  it("does the same when another bot takes the other half", async () => {
    await open();
    await press(chip("review"));
    await press(groupButton());
    chatWidth(500);
    await press(chipIn(0, "design"));
    expect(names()).toEqual(["구현", "디자이너"]);
    expect(groupPane()).toBeNull();
    await closeRight();
    expect(groupPane()).not.toBeNull();
  });

  it("leaves a split made from the menu as it was", async () => {
    await open();
    await press(groupButton());
    chatWidth(500);
    await act(async () => {
      await emit("split", "row");
    });
    await settle();
    expect(panes()).toHaveLength(2);
    expect(groupPane()).not.toBeNull();
  });
});

describe("the lead's reader part way up", () => {
  // happy-dom lays nothing out: a thread with lines is 2000 tall in a 500
  // view, and an empty one has nothing to scroll.
  beforeEach(() => {
    const stub = (name: "scrollHeight" | "clientHeight", px: (el: Element) => number) => {
      const owner = [HTMLElement.prototype, Element.prototype].find((p) => Object.getOwnPropertyDescriptor(p, name))!;
      vi.spyOn(owner as HTMLElement, name, "get").mockImplementation(function (this: Element) {
        return px(this);
      } as () => number);
    };
    stub("scrollHeight", (el) => (el.querySelector("[data-msg-id]") ? 2000 : 500));
    stub("clientHeight", () => 500);
  });
  const leadThread = () => panes()[0].querySelector<HTMLElement>(".thread")!;
  async function readUp() {
    await settle(100);
    await act(async () => {
      leadThread().scrollTop = 700;
      leadThread().dispatchEvent(new Event("scroll", { bubbles: true }));
    });
    await settle();
  }

  it("stays there when a split moves the chat off the composer", async () => {
    await open();
    await readUp();
    await act(async () => {
      await emit("split", "row");
    });
    await settle();
    await press([...document.querySelectorAll<HTMLElement>(".rail-row")].find((r) => r.textContent?.includes("리뷰어")));
    expect(names()).toEqual(["구현", "리뷰어"]);
    expect(composerSlot()).toBe("1");
    expect(leadThread().scrollTop).toBe(700);
  });

  it("stays there when the other half is closed by its ✕", async () => {
    await open();
    await readUp();
    await press(chip("review"));
    asked = [];
    await closeRight();
    expect(names()).toEqual(["구현"]);
    // Closed from where it was: its chat was not opened on the way.
    expect(asked.some(([cmd, a]) => cmd === "mark_read" && String(a.key).includes("review"))).toBe(false);
    expect(leadThread().scrollTop).toBe(700);
  });

  it("stays there when a bot is dropped beside it and takes the composer", async () => {
    await open();
    await readUp();
    // The chat area, which happy-dom gives no size.
    const real = Element.prototype.getBoundingClientRect;
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
      return this.tagName === "MAIN" ? ({ x: 200, y: 0, top: 0, left: 200, right: 1200, bottom: 600, width: 1000, height: 600 } as DOMRect) : real.call(this);
    });
    const row = [...document.querySelectorAll<HTMLElement>(".rail-row")].find((r) => r.textContent?.includes("리뷰어"))!;
    const at = (type: string, x: number, to: EventTarget) =>
      act(async () => {
        to.dispatchEvent(new PointerEvent(type, { bubbles: true, pointerId: 1, pointerType: "mouse", button: 0, buttons: type === "pointerup" ? 0 : 1, clientX: x, clientY: 300 }));
      });
    await at("pointerdown", 20, row);
    await at("pointermove", 600, window);
    await at("pointermove", 1150, window);
    await at("pointerup", 1150, window);
    await settle();
    expect(names()).toEqual(["구현", "리뷰어"]);
    expect(composerSlot()).toBe("1");
    expect(leadThread().scrollTop).toBe(700);
  });
});
