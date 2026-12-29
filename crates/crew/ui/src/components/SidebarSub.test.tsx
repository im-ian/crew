/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { setFocusedAt } from "../press";
import type { AgentInfo, Group } from "../types";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

import { ItemRow, Sidebar, type RailItem } from "./Sidebar";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;
const NOW = new Date(2026, 11, 18, 11, 2).getTime();

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
  (document as unknown as { elementsFromPoint: () => Element[] }).elementsFromPoint = () => [];
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  document.documentElement.classList.remove("rail-dragging");
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const bot = (id: string, name: string, over: Partial<AgentInfo> = {}): AgentInfo =>
  ({ id, name, status: "idle", cmd: [], cwd: "", routines: [], last_ts: NOW - 60_000, ...over }) as AgentInfo;
const lead = bot("lead", "설계자", { status: "working", task: "API 조사 맡기기" });
const dev = bot("dev", "개발자");
const resting = bot("sub1", "API 조사", { sub: { made_by: "lead" }, clears_at: NOW + 18 * 60_000 });
const working = bot("sub2", "문서 정리", { status: "working", task: "README 초안 쓰기", sub: { made_by: "lead" } });

const moved = vi.fn();

function sidebar(agents: AgentInfo[], groups: Group[], folded = false) {
  if (folded) localStorage.setItem("crew.rail-folded", "on");
  else localStorage.removeItem("crew.rail-folded");
  const noop = () => {};
  mount(
    <Sidebar
      agents={agents}
      groups={groups}
      ungrouped={[]}
      selected={null}
      selectedKind="agent"
      query=""
      renamingId={null}
      onQuery={noop}
      onSelectAgent={noop}
      onCreateMenu={noop}
      onAgentCtx={noop}
      onGroupCtx={noop}
      onGroupMenu={noop}
      onGroupNewBot={noop}
      onToggleGroup={noop}
      onRenameGroup={noop}
      onStartRenameGroup={noop}
      onRenameAgent={noop}
      onRenameDone={noop}
      onMove={moved}
      onReorderGroup={noop}
    />,
  );
}

const rows = () =>
  [...host!.querySelectorAll<HTMLElement>("[data-rail-row]")].map((r) => ({
    id: r.dataset.railRow!.replace("agent:", ""),
    cls: r.className,
    chip: r.querySelector(".sub-chip")?.textContent ?? null,
    line: r.querySelector(".agent-preview")?.textContent ?? null,
  }));

describe("sub bots in the sidebar (S2)", () => {
  const group = (items: string[], leadId = "lead"): Group => ({
    id: "g1",
    name: "쇼핑몰",
    collapsed: false,
    items: items.map((id) => `agent:${id}`),
    lead: leadId,
  });

  it("sit indented right under the bot that made it, with a chip and when they go", () => {
    sidebar([lead, dev, resting, working], [group(["lead", "dev", "sub1", "sub2"])]);
    const r = rows();
    expect(r.map((x) => x.id)).toEqual(["lead", "sub1", "sub2", "dev"]);
    expect(r[1].cls).toContain("sub-nested");
    expect(r[1].cls).not.toContain("sub-last");
    expect(r[2].cls).toContain("sub-nested");
    expect(r[2].cls).toContain("sub-last");
    expect(r[0].cls).not.toContain("sub-nested");
    expect(r[3].cls).not.toContain("sub-nested");
    expect([r[1].chip, r[2].chip, r[0].chip, r[3].chip]).toEqual(["서브", "서브", null, null]);
    // Resting: when Crew clears it away. Working: its work, as any bot.
    expect(r[1].line).toBe("쉬는 중 · 18분 뒤에 지워요.");
    expect(r[2].line).toBe("README 초안 쓰기");
    expect(host!.querySelector(".sub-chip")?.getAttribute("title")).toBe("설계자가 만든 서브 봇이에요.");
    // The time goes on, and so does the line.
    act(() => vi.advanceTimersByTime(17 * 60_000 + 30_000));
    expect(rows()[1].line).toBe("쉬는 중 · 곧 지워요.");
  });

  it("sits first without the indent or the chip once it is the group's lead, and still says when it goes", () => {
    // Crew moves a new lead first in its group's order.
    sidebar([lead, dev, resting], [group(["sub1", "lead", "dev"], "sub1")]);
    const r = rows();
    expect(r.map((x) => x.id)).toEqual(["sub1", "lead", "dev"]);
    expect(r[0].cls).not.toContain("sub-nested");
    expect(r[0].chip).toBeNull();
    expect(r[0].line).toBe("쉬는 중 · 18분 뒤에 지워요.");
  });

  it("is a plain row with its chip when its maker is in another group", () => {
    const other: Group = { id: "g2", name: "다른 팀", collapsed: false, items: ["agent:sub1"] };
    sidebar([lead, dev, resting], [group(["lead", "dev"]), other]);
    const kid = rows().find((x) => x.id === "sub1")!;
    expect(kid.cls).not.toContain("sub-nested");
    expect(kid.chip).toBe("서브");
    expect(kid.line).toBe("쉬는 중 · 18분 뒤에 지워요.");
  });

  it("says days when a resting sub bot has days left", () => {
    const days = bot("sub3", "긴 조사", { sub: { made_by: "lead" }, clears_at: NOW + 3 * 24 * 60 * 60_000 });
    const hours = bot("sub4", "짧은 조사", { sub: { made_by: "lead" }, clears_at: NOW + 5 * 60 * 60_000 });
    sidebar([lead, days, hours], [group(["lead", "sub3", "sub4"])]);
    const r = rows();
    expect(r[1].line).toBe("쉬는 중 · 3일 뒤에 지워요.");
    expect(r[2].line).toBe("쉬는 중 · 5시간 뒤에 지워요.");
    act(() => vi.advanceTimersByTime(2 * 60_000));
    expect(rows()[1].line).toBe("쉬는 중 · 3일 뒤에 지워요.");
  });

  it("keeps its place on the folded rail without the indent, the line said in its label", () => {
    sidebar([lead, dev, resting], [group(["lead", "dev", "sub1"])], true);
    const kid = host!.querySelector<HTMLElement>('[data-rail-row="agent:sub1"]')!;
    expect(kid.className).toContain("compact");
    expect(kid.className).toContain("sub-nested");
    expect(kid.getAttribute("aria-label")).toContain("설계자가 만든 서브 봇이에요.");
    expect(kid.getAttribute("aria-label")).toContain("쉬는 중 · 18분 뒤에 지워요.");
  });
});

describe("a row's marks", () => {
  it("end the line under the name, so the name line is the name and the time", () => {
    const busy = bot("lead", "설계자", { status: "working", waiting_on: ["dev"], watch: [{ what: "CI", since: NOW }] });
    sidebar([busy, dev], []);
    const row = host!.querySelector<HTMLElement>('[data-rail-row="agent:lead"]')!;
    for (const mark of [".watch-count", ".wait-chip"]) {
      expect(row.querySelector(`.rail-line2 .rail-marks ${mark}`)).not.toBeNull();
      expect(row.querySelector(`.agent-name ${mark}`)).toBeNull();
    }
    // A bot with nothing to say has no second line to draw.
    expect(host!.querySelector('[data-rail-row="agent:dev"] .rail-line2.is-marks > .rail-marks:empty')).not.toBeNull();
  });
});

describe("dropping a bot by a maker and its sub bots", () => {
  const box = (top: number, left = 0, width = 200) =>
    ({ top, bottom: top + 20, height: 20, left, right: left + width, width, x: left, y: top, toJSON: () => ({}) }) as DOMRect;
  const el = (sel: string) => host!.querySelector<HTMLElement>(sel)!;

  function drop(at: (x: number, y: number) => Element[], x: number, y: number) {
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
    setFocusedAt(Number.NEGATIVE_INFINITY);
    (document as unknown as { elementsFromPoint: (x: number, y: number) => Element[] }).elementsFromPoint = at;
    const from = el('[data-rail-row="agent:x"]');
    const pointer = (type: string, px: number, py: number, buttons: number) =>
      act(() => {
        (type === "pointerdown" ? from : window).dispatchEvent(
          new PointerEvent(type, { pointerId: 1, button: 0, buttons, clientX: px, clientY: py, bubbles: true, pointerType: "mouse" }),
        );
      });
    pointer("pointerdown", 100, 10, 1);
    pointer("pointermove", 100, 40, 1);
    pointer("pointermove", x, y, 1);
    pointer("pointerup", x, y, 0);
  }

  // Kept as [sub1, x, lead, dev], shown as x, lead, sub1, dev: the sub bot under its maker.
  function mountKept() {
    moved.mockClear();
    const x = bot("x", "새 봇");
    sidebar([lead, resting, x, dev], [{ id: "g1", name: "쇼핑몰", collapsed: false, items: ["agent:sub1", "agent:x", "agent:lead", "agent:dev"], lead: "lead" }]);
    expect(rows().map((r) => r.id)).toEqual(["x", "lead", "sub1", "dev"]);
    el('[data-rail-row="agent:lead"]').getBoundingClientRect = () => box(100);
    el('[data-rail-row="agent:sub1"]').getBoundingClientRect = () => box(124, 20, 180);
    el('[data-rail-group="g1"]').getBoundingClientRect = () => box(60, 0, 200);
  }

  it("lands below the sub bots, not where a sub bot is kept, when let go under the maker", () => {
    mountKept();
    drop(() => [el('[data-rail-row="agent:lead"]')], 100, 115);
    expect(moved).toHaveBeenCalledWith("agent", "x", "g1", "agent:dev", expect.any(Function));
  });

  it("lands below the sub bots when let go over the indent left of one", () => {
    mountKept();
    const kid = el('[data-rail-row="agent:sub1"]');
    const group = el('[data-rail-group="g1"]');
    drop((px) => (px < 20 ? [group] : [kid, group]), 8, 128);
    expect(moved).toHaveBeenCalledWith("agent", "x", "g1", "agent:dev", expect.any(Function));
  });
});

describe("a sub bot's row alone", () => {
  function row(agent: AgentInfo, preview = "끝났어요") {
    const item: RailItem = { key: `agent:${agent.id}`, kind: "agent", id: agent.id, name: agent.name, preview, agent };
    mount(<ItemRow item={item} agents={[lead, agent]} nest="last" />);
    return host!.querySelector<HTMLElement>(".rail-row")!;
  }

  it("shows its last line when nothing says when it goes", () => {
    const r = row(bot("sub3", "정리", { sub: { made_by: "lead" } }));
    expect(r.querySelector(".agent-preview")?.textContent).toBe("끝났어요");
    expect(r.querySelector(".sub-chip")?.textContent).toBe("서브");
  });

  it("is a plain bot's row once it is no sub bot", () => {
    const r = row(bot("plain", "평범"));
    expect(r.querySelector(".sub-chip")).toBeNull();
  });
});
