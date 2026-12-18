/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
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
  vi.useRealTimers();
});

const bot = (id: string, name: string, over: Partial<AgentInfo> = {}): AgentInfo =>
  ({ id, name, status: "idle", cmd: [], cwd: "", routines: [], last_ts: NOW - 60_000, ...over }) as AgentInfo;
const lead = bot("lead", "설계자", { status: "working", task: "API 조사 맡기기" });
const dev = bot("dev", "개발자");
const resting = bot("sub1", "API 조사", { sub: { made_by: "lead" }, clears_at: NOW + 18 * 60_000 });
const working = bot("sub2", "문서 정리", { status: "working", task: "README 초안 쓰기", sub: { made_by: "lead" } });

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
      onMove={noop}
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
    expect(r[1].line).toBe("쉬는 중 · 18분 뒤에 지워요");
    expect(r[2].line).toBe("README 초안 쓰기");
    expect(host!.querySelector(".sub-chip")?.getAttribute("title")).toBe("설계자가 만든 서브 봇이에요");
    // The time goes on, and so does the line.
    act(() => vi.advanceTimersByTime(17 * 60_000 + 30_000));
    expect(rows()[1].line).toBe("쉬는 중 · 곧 지워요");
  });

  it("is a plain row with its chip when its maker is in another group", () => {
    const other: Group = { id: "g2", name: "다른 팀", collapsed: false, items: ["agent:sub1"] };
    sidebar([lead, dev, resting], [group(["lead", "dev"]), other]);
    const kid = rows().find((x) => x.id === "sub1")!;
    expect(kid.cls).not.toContain("sub-nested");
    expect(kid.chip).toBe("서브");
    expect(kid.line).toBe("쉬는 중 · 18분 뒤에 지워요");
  });

  it("keeps its place on the folded rail without the indent, the line said in its label", () => {
    sidebar([lead, dev, resting], [group(["lead", "dev", "sub1"])], true);
    const kid = host!.querySelector<HTMLElement>('[data-rail-row="agent:sub1"]')!;
    expect(kid.className).toContain("compact");
    expect(kid.className).toContain("sub-nested");
    expect(kid.getAttribute("aria-label")).toContain("설계자가 만든 서브 봇이에요");
    expect(kid.getAttribute("aria-label")).toContain("쉬는 중 · 18분 뒤에 지워요");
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
