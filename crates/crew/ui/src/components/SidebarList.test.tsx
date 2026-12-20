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
let narrow = false;

beforeEach(() => {
  narrow = false;
  // Only the phone width query matches, when a test asks for it.
  window.matchMedia = ((q: string) => ({
    matches: narrow && q.includes("max-width"),
    media: q,
    addEventListener() {},
    removeEventListener() {},
  })) as never;
  (document as unknown as { elementsFromPoint: () => Element[] }).elementsFromPoint = () => [];
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  localStorage.removeItem("crew.rail-folded");
});

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

const NOW = Date.now();
const bot = (id: string, name: string, over: Partial<AgentInfo> = {}): AgentInfo =>
  ({ id, name, status: "idle", cmd: [], cwd: "", routines: [], last_ts: NOW - 60_000, ...over }) as AgentInfo;

function row(agent: AgentInfo, over: { unread?: boolean; compact?: boolean } = {}, preview = "PR 올렸어요") {
  const item: RailItem = { key: `agent:${agent.id}`, kind: "agent", id: agent.id, name: agent.name, preview, agent };
  mount(<ItemRow item={item} agents={[agent]} {...over} />);
  return document.querySelector<HTMLElement>(".rail-row")!;
}

const words = (r: Element) => [...r.querySelectorAll(".rail-word")].map((w) => w.textContent);

describe("a bot's row", () => {
  it("puts the unread dot on the line under the clock, and nowhere else", () => {
    const r = row(bot("a", "개발자"), { unread: true });
    expect(r.classList.contains("unread")).toBe(true);
    const line = r.querySelector(".rail-line2")!;
    expect(line.querySelector(".unread-dot.is-inline")).not.toBeNull();
    expect(line.lastElementChild?.classList.contains("unread-dot")).toBe(true);
    expect(r.querySelectorAll(".unread-dot")).toHaveLength(1);
    expect(r.querySelector(".rail-stamp")).not.toBeNull();
  });

  it("keeps the unread dot on the face of the folded rail", () => {
    const r = row(bot("a", "개발자"), { unread: true, compact: true });
    expect(r.querySelector(".unread-dot")).not.toBeNull();
    expect(r.querySelector(".unread-dot.is-inline")).toBeNull();
  });

  it("says in words that it waits for the user's answer, before the preview", () => {
    for (const over of [{ asking: true }, { status: "blocked" as const }]) {
      const r = row(bot("a", "디버거", over), {}, "로그를 지워도 될까요?");
      expect(words(r)).toEqual(["답 기다림"]);
      const line = r.querySelector(".rail-line2")!;
      expect(line.children[0].classList.contains("is-asking")).toBe(true);
      expect(line.querySelector(".agent-preview")?.textContent).toBe("로그를 지워도 될까요?");
      act(() => root?.unmount());
      host?.remove();
    }
  });

  it("says stopped for a bot that exited or whose turn failed, and not for one that waits", () => {
    expect(words(row(bot("a", "리뷰어", { status: "exited" })))).toEqual(["멈춤"]);
    act(() => root?.unmount());
    host?.remove();
    expect(words(row(bot("a", "리뷰어", { failed: true })))).toEqual(["멈춤"]);
    act(() => root?.unmount());
    host?.remove();
    expect(words(row(bot("a", "리뷰어", { failed: true, asking: true })))).toEqual(["답 기다림"]);
    act(() => root?.unmount());
    host?.remove();
    expect(words(row(bot("a", "리뷰어")))).toEqual([]);
  });

  it("says neither for a teammate's bot, whose question is its owner's", () => {
    const r = row(bot("a", "원격", { remote: "pc", asking: true, status: "exited" }));
    expect(words(r)).toEqual([]);
  });

  it("puts the sub bot word in the second line, not after the name", () => {
    const kid = bot("k", "문서 정리", { sub: { made_by: "lead" } });
    const r = row(kid);
    expect(r.querySelector(".agent-name .sub-chip")).toBeNull();
    expect(r.querySelector(".rail-line2 .sub-chip.rail-word")?.textContent).toBe("서브");
    // Beside a status word, the same place and shape.
    act(() => root?.unmount());
    host?.remove();
    const both = row(bot("k", "문서 정리", { sub: { made_by: "lead" }, asking: true }));
    expect(words(both)).toEqual(["서브", "답 기다림"]);
  });
});

const noop = () => {};
function sidebar(agents: AgentInfo[], groups: Group[], folded = false) {
  if (folded) localStorage.setItem("crew.rail-folded", "on");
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

const group = (over: Partial<Group> = {}): Group => ({
  id: "g1",
  name: "쇼핑몰",
  collapsed: false,
  items: ["agent:a", "agent:b", "agent:c"],
  lead: "a",
  ...over,
});
const crew = [
  bot("a", "상품팀", { status: "working", task: "문구 다듬기" }),
  bot("b", "디버거", { asking: true }),
  bot("c", "리뷰어"),
];
const head = () => document.querySelector<HTMLElement>(".group-head")!;

describe("a group's head", () => {
  it("shows how many bots it holds, with no box around the group", () => {
    sidebar(crew, [group()]);
    expect(head().querySelector(".group-count")?.textContent).toBe("3");
    expect(head().querySelector(".group-summary")).toBeNull();
    expect(document.querySelector(".rail-section.grouped")).not.toBeNull();
  });

  it("says what is going on inside a folded group: who waits for an answer first, then who works", () => {
    sidebar(crew, [group({ collapsed: true })]);
    const items = [...head().querySelectorAll(".group-summary-item")].map((x) => x.textContent);
    expect(items).toEqual(["답 기다림 1", "1 작업 중"]);
    expect(head().querySelector(".group-fold-dot")).toBeNull();
    // Not the unread count, and nothing when nobody works or waits.
    expect(head().textContent).not.toContain("안 읽");
    act(() => root?.unmount());
    host?.remove();
    sidebar([bot("a", "a"), bot("b", "b"), bot("c", "c")], [group({ collapsed: true })]);
    expect(head().querySelector(".group-summary")).toBeNull();
  });

  it("keeps the dot on the folded rail, where there is no room for words", () => {
    sidebar(crew, [group({ collapsed: true, lead: undefined })], true);
    expect(head().querySelector(".group-summary")).toBeNull();
    expect(head().querySelector(".group-count")).toBeNull();
    expect(head().querySelector(".group-fold-dot")).not.toBeNull();
  });

  it("has a + and a ⋯ on a computer, and only the ⋯ on a phone", () => {
    sidebar(crew, [group()]);
    expect([...head().querySelectorAll(".group-more")].map((b) => b.getAttribute("aria-label"))).toEqual([
      "이 그룹에 새 봇",
      "더 보기",
    ]);
    act(() => root?.unmount());
    host?.remove();
    narrow = true;
    sidebar(crew, [group()]);
    expect([...head().querySelectorAll(".group-more")].map((b) => b.getAttribute("aria-label"))).toEqual(["더 보기"]);
  });
});
