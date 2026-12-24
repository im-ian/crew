/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo } from "../types";
import { ItemRow, type RailItem } from "./Sidebar";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
});

const bot = (over: Partial<AgentInfo> = {}): AgentInfo =>
  ({ id: "dev", name: "개발자", status: "idle", cmd: [], cwd: "", routines: [], ...over }) as AgentInfo;

function row(agent: AgentInfo, preview = "PR 올렸어요", over: { active?: boolean; compact?: boolean } = {}) {
  const item: RailItem = { key: `agent:${agent.id}`, kind: "agent", id: agent.id, name: agent.name, preview, agent };
  mount(<ItemRow item={item} agents={[agent]} {...over} />);
  return document.querySelector<HTMLElement>(".rail-row")!;
}

describe("a sidebar row for a bot out of its AI's plan", () => {
  it("is translucent, sleeps, says why instead of the last message, and has no dot", () => {
    const r = row(bot({ asleep: { cli: "grok" } }));
    expect(r.classList.contains("is-asleep")).toBe(true);
    expect(r.querySelector(".avatar")?.classList.contains("is-asleep")).toBe(true);
    expect(r.querySelector(".avatar svg.avatar-face")?.classList.contains("is-exited")).toBe(true);
    expect(r.querySelector(".agent-preview")?.textContent).toBe("잠듦 · grok 한도 · 풀리는 시각 확인 중");
    expect(r.querySelector(".badge")).toBeNull();
    expect(r.textContent).not.toContain("PR 올렸어요");
  });

  it("says when its limit ends, when that is known", () => {
    const until = Math.floor(new Date(2099, 5, 2, 15, 0).getTime() / 1000);
    const r = row(bot({ asleep: { cli: "grok", until } }));
    expect(r.querySelector(".agent-preview")?.textContent).toBe("잠듦 · grok 한도 · 6/2 15:00에 풀림");
  });

  it("stays awake when another AI covers it: its mark on the face, and its usual line", () => {
    const r = row(bot({ covered: { from: "grok", to: "claude" } }));
    expect(r.classList.contains("is-asleep")).toBe(false);
    expect(r.querySelector(".avatar svg.avatar-face")?.classList.contains("is-idle")).toBe(true);
    const chip = r.querySelector(".cover-chip");
    // ⇄ alone: which AI it is shows in the chat header, not in the list.
    expect(chip?.textContent).toBe("");
    expect(chip?.querySelector("svg")).not.toBeNull();
    expect(r.querySelector(".ai-logo")).toBeNull();
    const line = r.querySelector(".agent-preview");
    expect(line?.textContent).toBe("PR 올렸어요");
    expect(line?.classList.contains("rest-line")).toBe(false);
    // Only the tooltips of the mark and the line say who stands in.
    expect(chip?.getAttribute("title")).toBe("Grok 한도가 차서 Claude가 대신 답하고 있어요.");
    expect(line?.getAttribute("title")).toBe("Grok 한도가 차서 Claude가 대신 답하고 있어요.");
    expect(r.textContent).not.toContain("대신 답하고");
  });

  it("marks a turn on an API key with the same ⇄, the key said only in the tooltip", () => {
    const r = row(bot({ covered: { from: "claude", to: "claude", via_key: "WORK_KEY" } }));
    const chip = r.querySelector(".cover-chip");
    expect(chip?.className).toBe("cover-chip");
    expect(chip?.querySelectorAll("svg")).toHaveLength(1);
    expect(chip?.getAttribute("title")).toBe("Claude 한도가 차서 Claude API 키로 대신 답하고 있어요.");
  });

  it("keeps the work it was handed on the line too, with the tooltip adding who stands in", () => {
    const r = row(bot({ covered: { from: "grok", to: "claude" }, task: "입력칸 접기", watch: [{ what: "CI", since: 1 }] }));
    const line = r.querySelector(".agent-preview.task-line");
    expect(line?.textContent).toBe("입력칸 접기");
    expect(line?.getAttribute("title")).toBe("입력칸 접기\nGrok 한도가 차서 Claude가 대신 답하고 있어요.");
  });

  it("a folded rail names who stands in in the row's label, where there is no line", () => {
    const r = row(bot({ covered: { from: "grok", to: "claude" } }), "", { compact: true });
    expect(r.getAttribute("aria-label")).toContain("Grok 한도가 차서 Claude가 대신 답하고 있어요.");
  });

  it("is the usual row for a bot with no limit: its last message, nothing else", () => {
    const r = row(bot());
    expect(r.classList.contains("is-asleep")).toBe(false);
    expect(r.querySelector(".cover-chip")).toBeNull();
    expect(r.querySelector(".agent-preview")?.textContent).toBe("PR 올렸어요");
  });

  it("leaves a working bot alone even with the daemon's mark: a turn is what it shows", () => {
    const r = row(bot({ status: "working", asleep: { cli: "grok" } }));
    expect(r.classList.contains("is-asleep")).toBe(false);
    expect(r.querySelector(".agent-preview")?.textContent).toBe("PR 올렸어요");
  });

  it("a folded rail names the reason in the row's label, where there is no line", () => {
    const r = row(bot({ asleep: { cli: "grok" } }), "", { compact: true });
    expect(r.getAttribute("aria-label")).toContain("잠듦 · grok 한도");
  });
});

describe("a sidebar row shows the work a teammate handed over", () => {
  const task = "입력칸을 한 줄로 접고 카드가 가리지 않게";

  it("replaces the last message while the bot is working, and names it on the row", () => {
    const r = row(bot({ status: "working", task }));
    const line = r.querySelector(".agent-preview.task-line");
    expect(line?.textContent).toBe(task);
    expect(line?.getAttribute("title")).toBe(task);
    expect(line?.querySelector("svg")).not.toBeNull();
    expect(r.textContent).not.toContain("PR 올렸어요");
  });

  it("names the work on a folded rail, where the line is hidden", () => {
    const r = row(bot({ status: "working", task }), "PR 올렸어요", { compact: true });
    expect(r.getAttribute("aria-label")).toContain(task);
  });

  it("does the same while a turn is blocked", () => {
    const blocked = row(bot({ status: "blocked", task }));
    expect(blocked.querySelector(".task-line")?.textContent).toBe(task);
  });

  it("does the same while background work is still running", () => {
    const watching = row(bot({ status: "idle", task, watch: [{ what: "CI", since: 1 }] }));
    expect(watching.querySelector(".task-line")?.textContent).toBe(task);
  });

  it("keeps the last message once the bot is idle", () => {
    const idle = row(bot({ task }));
    expect(idle.querySelector(".task-line")).toBeNull();
    expect(idle.querySelector(".agent-preview")?.textContent).toBe("PR 올렸어요");
  });

  it("keeps the reason when the bot is asleep, even if a line was saved", () => {
    const asleep = row(bot({ task, asleep: { cli: "grok" } }));
    expect(asleep.querySelector(".task-line")).toBeNull();
    expect(asleep.querySelector(".agent-preview")?.textContent).toContain("잠듦");
  });
});
