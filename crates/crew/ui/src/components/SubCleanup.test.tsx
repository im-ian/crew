/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, Group, SubCleanupView } from "../types";

const { calls, state } = vi.hoisted(() => ({
  calls: [] as unknown[][],
  state: { view: null as unknown, fail: "", hold: null as Promise<void> | null },
}));

vi.mock("../api", () => ({
  api: {
    getSubCleanup: async (bot: string) => {
      calls.push(["get", bot]);
      return state.view;
    },
    setSubCleanup: async (bot: string, change: Record<string, unknown>) => {
      calls.push(["set", bot, change]);
      if (state.hold) await state.hold;
      if (state.fail) throw new Error(state.fail);
      const v = state.view as SubCleanupView;
      const next = {
        ...v,
        archive_on_remove: (change.archiveOnRemove as boolean | undefined) ?? v.archive_on_remove,
        idle_min: (change.idleMin as number | undefined) ?? v.idle_min,
      };
      state.view = next;
      return next;
    },
  },
}));

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

// The other tabs are their own tests' business.
vi.mock("./InfoPane", () => ({ InfoPane: () => <div className="info-stub" /> }));
vi.mock("./RoutinesModal", () => ({ RoutinesModal: () => null }));
vi.mock("./ArchivePane", () => ({ ArchivePane: () => null }));
vi.mock("./FeedbackPane", () => ({ FeedbackPane: () => null }));

import { SubCleanup, leadsGroup } from "./SubCleanup";
import { AgentPane, PANE_TABS } from "./AgentPane";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;
const lead = { id: "lead", name: "설계자" } as AgentInfo;
const mate = { id: "mate", name: "개발자" } as AgentInfo;
const kid = { id: "kid", name: "API 조사", sub: { made_by: "lead" } } as AgentInfo;
const groups: Group[] = [
  { id: "g1", name: "쇼핑몰", collapsed: false, items: ["agent:lead", "agent:mate", "agent:kid"], lead: "lead" },
];
const view = (over: Partial<SubCleanupView> = {}): SubCleanupView => ({
  lead: true,
  sub: false,
  archive_on_remove: true,
  idle_min: 30,
  ...over,
});

async function mount(agent: AgentInfo = lead, leads = true) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(<SubCleanup open agent={agent} leads={leads} />);
  });
}

const section = () => host!.querySelector(".sub-cleanup");
const sw = () => host!.querySelector<HTMLInputElement>(".sub-cleanup .is-switch .switch")!;
const idle = () => host!.querySelector<HTMLSelectElement>(".sub-cleanup-idle select")!;

beforeEach(() => {
  calls.length = 0;
  state.view = view();
  state.fail = "";
  state.hold = null;
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  document.documentElement.classList.remove("is-web");
});

describe("the sub bot clean-up", () => {
  it("shows a lead its clean-up, with what it means in whole sentences", async () => {
    await mount();
    expect(calls).toEqual([["get", "lead"]]);
    expect(host!.querySelector(".sub-cleanup .set-group-title")?.textContent).toBe("서브 봇 정리");
    expect(host!.querySelector(".sub-cleanup .set-group-lede")?.textContent).toBe(
      "이 봇은 그룹의 대표 봇이라 일이 몰리면 서브 봇을 만들 수 있어요. 만들 때마다 카드로 묻고, 다 쓴 서브 봇은 정리돼요.",
    );
    expect(sw().checked).toBe(true);
    expect(sw().getAttribute("role")).toBe("switch");
    expect(idle().value).toBe("30");
    expect([...host!.querySelectorAll(".sub-cleanup-idle option")].map((o) => o.textContent)).toEqual([
      "10분",
      "30분",
      "1시간",
      "2시간",
      "1일",
      "3일",
      "7일",
      "30일",
    ]);
    // Nothing about rights is left to pick.
    expect(host!.textContent).not.toContain("권한");
    expect(host!.querySelector(".preset")).toBeNull();
  });

  it("saves the keeping and the rest on their own", async () => {
    state.view = view({ idle_min: 45 });
    await mount();
    // A rest saved some other way is still listed.
    expect([...host!.querySelectorAll(".sub-cleanup-idle option")].map((o) => o.textContent)).toEqual([
      "10분",
      "30분",
      "45분",
      "1시간",
      "2시간",
      "1일",
      "3일",
      "7일",
      "30일",
    ]);
    await act(async () => sw().click());
    expect(calls[1]).toEqual(["set", "lead", { archiveOnRemove: false }]);
    expect(sw().checked).toBe(false);
    await act(async () => {
      idle().value = "60";
      idle().dispatchEvent(new Event("change", { bubbles: true }));
    });
    expect(calls[2]).toEqual(["set", "lead", { idleMin: 60 }]);
    expect(idle().value).toBe("60");
  });

  it("says in a whole sentence when a save fails, and keeps what it had", async () => {
    await mount();
    state.fail = "daemon is not running";
    await act(async () => sw().click());
    expect(host!.querySelector(".sub-cleanup .set-note.is-error")?.textContent).toBe(
      "서브 봇 정리 설정을 저장하지 못했어요. 다시 해 주세요. (daemon is not running)",
    );
    expect(sw().checked).toBe(true);
  });

  it("says so when it cannot be read", async () => {
    state.view = Promise.reject(new Error("no daemon"));
    await mount();
    expect(host!.querySelector(".sub-cleanup .set-note.is-error")?.textContent).toBe(
      "서브 봇 정리 설정을 불러오지 못했어요. 봇 설정을 다시 열어 주세요. (no daemon)",
    );
  });

  it("is not there for a bot that does not lead, nor for a sub bot", async () => {
    await mount(mate, false);
    expect(section()).toBeNull();
    act(() => root?.unmount());
    await mount(kid, true);
    expect(section()).toBeNull();
    expect(calls).toEqual([]);
    // The daemon has the last word: a lead it does not count is none.
    state.view = view({ lead: false });
    act(() => root?.unmount());
    await mount();
    expect(calls).toEqual([["get", "lead"]]);
    expect(section()).toBeNull();
  });

  it("can be used again when another bot is shown before a save comes back", async () => {
    await mount();
    let let_go = () => {};
    state.hold = new Promise<void>((done) => (let_go = done));
    await act(async () => sw().click());
    expect(sw().disabled).toBe(true);
    const lead2 = { id: "lead2", name: "기획자" } as AgentInfo;
    await act(async () => root?.render(<SubCleanup open agent={lead2} leads />));
    await act(async () => let_go());
    expect(calls[calls.length - 1]).toEqual(["get", "lead2"]);
    expect(sw().disabled).toBe(false);
  });

  it("works the same on the phone", async () => {
    document.documentElement.classList.add("is-web");
    await mount();
    await act(async () => sw().click());
    expect(calls[1]).toEqual(["set", "lead", { archiveOnRemove: false }]);
    expect(sw().checked).toBe(false);
  });

  it("knows a lead from the groups", () => {
    expect(leadsGroup(groups, "lead")).toBe(true);
    expect(leadsGroup(groups, "mate")).toBe(false);
    expect(leadsGroup(groups, null)).toBe(false);
    // A lead that is not in its group leads nothing.
    expect(leadsGroup([{ ...groups[0], items: ["agent:mate"] }], "lead")).toBe(false);
  });
});

describe("the bot info sheet", () => {
  async function sheet(agent: AgentInfo) {
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
    const noop = async () => {};
    await act(async () => {
      root?.render(
        <AgentPane
          open
          tab="info"
          agent={agent}
          onTab={() => {}}
          onClose={() => {}}
          onReset={() => {}}
          onRemove={() => {}}
          onArchive={() => {}}
          onSetFace={noop}
          onSave={noop}
          onSetCli={async () => true}
          onToggleRoutine={noop}
          onDeleteRoutine={noop}
          onRunRoutine={noop}
          agents={[lead, mate, kid]}
          groups={groups}
          messages={null}
          onJump={() => {}}
        />,
      );
    });
  }

  it("has four tabs and no Permissions tab", async () => {
    expect(PANE_TABS).toEqual(["info", "routines", "archive", "feedback"]);
    await sheet(lead);
    const tabs = [...host!.querySelectorAll(".pane-tabs button")].map((b) => b.textContent);
    expect(tabs).toEqual(["봇 정보", "루틴", "보관함", "피드백"]);
    expect(host!.querySelector(".pane-tabs")!.className).toBe("pane-tabs");
  });

  it("shows the clean-up under a lead's info and under no other bot's", async () => {
    await sheet(lead);
    const info = host!.querySelector(".info-stub")!.parentElement!;
    expect(info.querySelector(".sub-cleanup")).not.toBeNull();
    expect(info.lastElementChild?.classList.contains("sub-cleanup")).toBe(true);
    act(() => root?.unmount());
    calls.length = 0;
    await sheet(mate);
    expect(host!.querySelector(".sub-cleanup")).toBeNull();
    act(() => root?.unmount());
    await sheet(kid);
    expect(host!.querySelector(".sub-cleanup")).toBeNull();
    expect(calls).toEqual([]);
  });
});
