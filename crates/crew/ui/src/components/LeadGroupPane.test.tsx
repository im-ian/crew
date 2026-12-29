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

import { LeadGroupPane } from "./LeadGroupPane";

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
  ({ id, name, status: "idle", cmd: [], cwd: "", routines: [], last_ts: NOW - 60_000, preview: "마지막 줄", ...over }) as AgentInfo;

const group: Group = { id: "g", name: "Crew", collapsed: false, items: [] };

function pane(bots: AgentInfo[]) {
  mount(
    <LeadGroupPane group={group} bots={bots} agents={bots} leadId={bots[0].id} onPick={() => {}} onClose={() => {}} />,
  );
}

const rowOf = (name: string) =>
  [...document.querySelectorAll<HTMLElement>(".lead-row")].find(
    (r) => r.querySelector(".agent-name-text")?.textContent === name,
  )!;

describe("LeadGroupPane rows", () => {
  it("shows another AI answering as the two logos, the sentence only for the pointer", () => {
    pane([bot("lead", "설계자"), bot("pm", "PM", { covered: { from: "grok", to: "claude" } })]);
    const mark = rowOf("PM").querySelector<HTMLElement>(".head-status.is-covered")!;
    expect(mark.querySelectorAll(".cover-route .ai-logo, .cover-route svg, .cover-route img").length).toBeGreaterThan(0);
    expect(mark.querySelector(".cover-arrow")).not.toBeNull();
    expect(mark.textContent?.trim()).toBe("");
    expect(mark.getAttribute("role")).toBe("img");
    expect(mark.title).toMatch(/Claude/);
    expect(mark.getAttribute("aria-label")).toBe(mark.title);
    // The preview keeps the room the sentence took.
    expect(rowOf("PM").querySelector(".lead-row-preview")?.textContent).toBe("마지막 줄");
  });

  it("shows a one-word state as its dot alone, the word for the pointer", () => {
    pane([
      bot("lead", "설계자"),
      bot("a", "대기 봇"),
      bot("b", "작업 봇", { status: "working" }),
      bot("c", "확인 봇", { status: "blocked" }),
    ]);
    for (const [name, tone, word] of [
      ["대기 봇", "idle", "대기"],
      ["작업 봇", "working", "작업 중"],
      ["확인 봇", "blocked", "답변 대기"],
    ]) {
      const dot = rowOf(name).querySelector<HTMLElement>(".head-status")!;
      expect(dot.className, name).toBe(`head-status is-${tone} is-dot`);
      expect(dot.textContent, name).toBe("");
      expect(dot.title, name).toBe(word);
      expect(dot.getAttribute("aria-label"), name).toBe(word);
    }
  });

  it("keeps the words that say why: asleep, and waiting on bots beside the dot", () => {
    pane([
      bot("lead", "설계자"),
      bot("z", "잠든 봇", { asleep: { cli: "grok", until: Math.floor(NOW / 1000) + 3600 } as AgentInfo["asleep"] }),
      bot("w", "기다리는 봇", { status: "working", waiting_on: ["lead", "z"] }),
    ]);
    const asleep = rowOf("잠든 봇");
    expect(asleep.classList.contains("is-asleep")).toBe(true);
    expect(asleep.querySelector(".head-status.is-asleep .head-status-text")?.textContent).toMatch(/^잠듦 · /);
    const waiting = rowOf("기다리는 봇");
    expect(waiting.querySelector(".head-status.is-working.is-dot")).not.toBeNull();
    expect(waiting.querySelector(".head-status.is-waiting")?.textContent).toBe("기다리는 중 2");
  });

  it("draws sub bots under their maker as the sidebar does: tree line, chip, and when they are cleared", () => {
    pane([
      bot("lead", "설계자"),
      bot("dev", "개발자"),
      bot("s1", "API 조사", { sub: { made_by: "lead" }, clears_at: NOW + 18 * 60_000 }),
      bot("s2", "문서 정리", { status: "working", sub: { made_by: "lead" } }),
    ]);
    const names = [...document.querySelectorAll(".lead-row .agent-name-text")].map((n) => n.textContent);
    expect(names).toEqual(["설계자", "API 조사", "문서 정리", "개발자"]);
    const first = rowOf("API 조사");
    const last = rowOf("문서 정리");
    expect(first.className).toContain("sub-nested");
    expect(first.className).not.toContain("sub-last");
    expect(last.className).toContain("sub-nested sub-last");
    expect(first.querySelector(".sub-chip")?.textContent).toBe("서브");
    expect(first.querySelector<HTMLElement>(".sub-chip")?.title).toBe("설계자가 만든 서브 봇이에요.");
    expect(first.querySelector(".clear-line")?.textContent).toBe("쉬는 중 · 18분 뒤에 지워요.");
    // A working sub bot shows its state and line, not the clean-up.
    expect(last.querySelector(".clear-line")).toBeNull();
    expect(rowOf("개발자").className).not.toContain("sub-nested");
  });

  it("keeps twelve sub bots readable under their maker", () => {
    const subs = Array.from({ length: 12 }, (_, i) =>
      bot(`s${i}`, `서브 ${i + 1}`, { sub: { made_by: "lead" }, task: "조사" }),
    );
    pane([bot("lead", "설계자"), ...subs, bot("dev", "개발자")]);
    const names = [...document.querySelectorAll(".lead-row .agent-name-text")].map((n) => n.textContent);
    expect(names).toEqual(["설계자", ...subs.map((s) => s.name), "개발자"]);
    expect(document.querySelectorAll(".lead-row.sub-nested")).toHaveLength(12);
    expect(document.querySelectorAll(".lead-row.sub-last")).toHaveLength(1);
    expect(rowOf("서브 12").querySelector(".sub-chip")?.textContent).toBe("서브");
  });

  it("counts a bot's background work beside its name, as the sidebar does", () => {
    pane([bot("lead", "설계자"), bot("ci", "CI", { watch: [{ what: "CI 지켜보기", since: NOW - 120_000 }] })]);
    const count = rowOf("CI").querySelector<HTMLElement>(".watch-count")!;
    expect(count.textContent).toBe("1");
    expect(count.title).toBe("백그라운드 작업 1개");
  });
});
