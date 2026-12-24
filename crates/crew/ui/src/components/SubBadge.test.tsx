/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, ChatMessage, SubAgent } from "../types";
import { ChatThread } from "./ChatThread";
import { SubBadge } from "./SubBadge";

vi.mock("../LocaleContext", () => {
  const t = (key: any, vars?: any) => translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});
(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root;
let host: HTMLElement;
function mount() {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
}
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

const sub = (over: Partial<SubAgent>): SubAgent => ({ id: "t1", kind: "Explore", what: "Find it", state: "done", since: Date.now() - 20_000, until: Date.now() - 8_000, ...over });
const bot = (over: Partial<AgentInfo> = {}) => ({ id: "me", name: "구현", status: "working", ...over }) as AgentInfo;

it("is not there while nothing runs", async () => {
  mount();
  await act(async () => root.render(<SubBadge agent={bot({ subagents: [sub({})] })} />));
  expect(host.querySelector(".head-sub")).toBeNull();
});

it("counts the subagents and the background tasks, with the bot mark and no 하위 in its words", async () => {
  mount();
  const agent = bot({
    subagents: [sub({}), sub({ id: "t2", state: "running", until: null }), sub({ id: "t3", state: "failed" })],
    watch: [{ what: "gh pr checks 712 --watch", since: Date.now() - 120_000 }],
  });
  await act(async () => root.render(<SubBadge agent={agent} />));
  const badge = host.querySelector<HTMLElement>(".head-sub")!;
  expect(badge.textContent).toBe("3· 백그라운드 1개");
  expect(badge.querySelector("svg")).not.toBeNull();
  expect(badge.getAttribute("aria-label")).toBe("하위 에이전트 3개, 백그라운드 1개");
  expect(badge.classList.contains("is-running")).toBe(true);
});

it("opens the list: each subagent with its state and time, then the background tasks", async () => {
  mount();
  const agent = bot({
    subagents: [
      sub({ report: "여기 있어요." }),
      sub({ id: "t2", kind: "general-purpose", what: "Write tests", state: "running", since: Date.now() - 120_000, until: null }),
      sub({ id: "t3", kind: "code-reviewer", what: "Check focus", state: "failed", since: 0, until: 41_000 }),
    ],
    watch: [{ what: "gh pr checks 712 --watch", since: Date.now() - 120_000 }],
  });
  await act(async () => root.render(<SubBadge agent={agent} />));
  await act(async () => host.querySelector<HTMLButtonElement>(".head-sub")!.click());
  const pop = host.querySelector(".sub-pop")!;
  expect([...pop.querySelectorAll(".sub-heading")].map((h) => h.textContent)).toEqual(["하위 에이전트 3개", "백그라운드 1개"]);
  const rows = [...pop.querySelectorAll<HTMLElement>(".sub-item")].map((li) => li.textContent);
  expect(rows[0]).toBe("ExploreFind it12초");
  expect(rows[1]).toBe("general-purposeWrite tests2분째");
  expect(rows[2]).toBe("code-reviewerCheck focus실패 · 41초");
  expect(rows[3]).toContain("gh pr checks 712 --watch");
  // A running one has no report to open; one that ended has.
  const buttons = [...pop.querySelectorAll<HTMLButtonElement>("button.sub-row")];
  expect(buttons.map((b) => b.disabled)).toEqual([false, true, false]);
  await act(async () => buttons[0].click());
  expect(pop.querySelector(".sub-report")?.textContent).toBe("여기 있어요.");
  await act(async () => buttons[2].click());
  expect(pop.querySelectorAll(".sub-report")[1].textContent).toBe("돌려준 보고가 없어요.");
});

it("closes on Escape", async () => {
  mount();
  await act(async () => root.render(<SubBadge agent={bot({ subagents: [sub({ state: "running", until: null })] })} />));
  await act(async () => host.querySelector<HTMLButtonElement>(".head-sub")!.click());
  await act(async () => new Promise((r) => setTimeout(r, 5)));
  expect(host.querySelector(".sub-pop")).not.toBeNull();
  await act(async () => document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
  expect(host.querySelector(".sub-pop")).toBeNull();
});

const row = (id: string, from: string, kind: "sent" | "received", over: Partial<ChatMessage> = {}) =>
  ({ id, role: "system", from, kind, text: "내용", ts: 1000, ...over }) as ChatMessage;

it("keeps one line in the thread for the subagents, apart from the teammates, and opens it to the list", async () => {
  mount();
  const agent = bot({ status: "idle" });
  const messages: ChatMessage[] = [
    { id: "u", role: "user", from: "user", text: "해 줘", ts: 900 } as ChatMessage,
    row("a1", "to:sub:t1:Explore", "sent", { sub: sub({ report: "찾았어요." }) }),
    row("a2", "sub:t1:Explore", "received", { text: "찾았어요.", ts: 1100 }),
    row("b1", "to:sub:t2:Plan", "sent", { sub: sub({ id: "t2", kind: "Plan", state: "failed" }) }),
    row("c1", "to:review", "sent"),
    { id: "z", role: "assistant", from: "me", text: "끝났어요", ts: 3000 } as ChatMessage,
  ];
  const teammates = [agent, { id: "review", name: "리뷰어", status: "idle" } as AgentInfo];
  await act(async () =>
    root.render(<ChatThread messages={messages} agents={teammates} selected="me" selectedKind="agent" currentAgent={agent} stick={false} onStick={() => {}} />),
  );
  const line = host.querySelector<HTMLButtonElement>(".sub-run-head")!;
  expect(line.textContent).toBe("작업을 2개로 나눠 맡겼어요.");
  expect(line.getAttribute("aria-label")).toBe("하위 에이전트 2개에 작업을 나눠 맡겼어요.");
  expect(line.querySelector("svg")).not.toBeNull();
  // The teammate stays on the line about who the bot talked with.
  expect(host.querySelector(".note-run-list")?.textContent).toContain("리뷰어");
  expect(host.querySelector(".note-run-list")?.textContent).not.toContain("Explore");
  expect(host.querySelector(".sub-list")).toBeNull();
  await act(async () => line.click());
  expect([...host.querySelectorAll(".sub-item")].map((li) => li.querySelector(".sub-kind")?.textContent)).toEqual(["Explore", "Plan"]);
  expect(host.querySelector(".sub-run .sub-time.is-x, .sub-run .sub-item.is-failed .sub-time")?.textContent).toContain("실패");
});

it("does not say the work was split when only one subagent did it", async () => {
  mount();
  const agent = bot({ status: "idle" });
  const messages: ChatMessage[] = [
    { id: "u", role: "user", from: "user", text: "해 줘", ts: 900 } as ChatMessage,
    row("a1", "to:sub:t1:Explore", "sent", { sub: sub({ report: "찾았어요." }) }),
  ];
  await act(async () =>
    root.render(<ChatThread messages={messages} agents={[agent]} selected="me" selectedKind="agent" currentAgent={agent} stick={false} onStick={() => {}} />),
  );
  const line = host.querySelector<HTMLButtonElement>(".sub-run-head")!;
  expect(line.textContent).toBe("하위 에이전트에게 작업을 맡겼어요.");
  expect(line.getAttribute("aria-label")).toBe("하위 에이전트에게 작업을 맡겼어요.");
  expect(translate("en", "sub.handedToOne")).toBe("Handed work to a subagent");
});

it("still says a subagent is running only while the bot lists it, so a restart does not leave a spinner", async () => {
  mount();
  const agent = bot({ status: "idle" });
  const messages = [
    { id: "u", role: "user", from: "user", text: "해 줘", ts: 900 } as ChatMessage,
    row("a1", "to:sub:t1:Explore", "sent", { sub: sub({ state: "running", until: null }) }),
  ];
  await act(async () =>
    root.render(<ChatThread messages={messages} agents={[agent]} selected="me" selectedKind="agent" currentAgent={agent} stick={false} onStick={() => {}} />),
  );
  expect(host.querySelector(".sub-run-ring")).toBeNull();
  await act(async () => host.querySelector<HTMLButtonElement>(".sub-run-head")!.click());
  expect(host.querySelector(".sub-item")?.className).toContain("is-stopped");
});
