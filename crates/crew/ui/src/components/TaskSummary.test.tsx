/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, Group } from "../types";
import { LeadGroupPane } from "./LeadGroupPane";
import { MentionMenu } from "./MentionMenu";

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

const task = "입력칸을 한 줄로 접고 카드가 가리지 않게";
const bot = (over: Partial<AgentInfo> = {}): AgentInfo =>
  ({ id: "dev", name: "개발자", status: "working", cmd: [], cwd: "", routines: [], preview: "PR 올렸어요", ...over }) as AgentInfo;

describe("where a teammate's current work is shown", () => {
  it("puts the line under the name in the lead's member list, and keeps status when there is none", () => {
    const group: Group = { id: "g", name: "Crew", collapsed: false, items: ["agent:dev", "agent:idle"], lead: "lead" };
    const working = bot({ task });
    const idle = bot({ id: "idle", name: "쉬어요", status: "idle", task: "" });
    mount(
      <LeadGroupPane group={group} bots={[working, idle]} agents={[working, idle]} leadId="lead" onPick={() => {}} onClose={() => {}} />,
    );
    const rows = [...document.querySelectorAll<HTMLElement>(".lead-row")];
    expect(rows[0].querySelector(".lead-task")?.textContent).toBe(task);
    expect(rows[0].querySelector(".lead-task")?.getAttribute("title")).toBe(task);
    expect(rows[0].querySelector(".lead-row-line")).toBeNull();
    expect(rows[1].querySelector(".lead-task")).toBeNull();
    // Its status is the dot, with the word for the pointer.
    expect(rows[1].querySelector<HTMLElement>(".head-status.is-idle.is-dot")?.title).toBe("대기");
    expect(rows[1].textContent).toContain("PR 올렸어요");
  });

  it("puts the line beside the name in the @ menu", () => {
    const withTask = bot({ task });
    const plain = bot({ id: "plain", name: "그냥", task: undefined });
    mount(<MentionMenu bots={[withTask, plain]} active={0} onPick={() => {}} />);
    const [first, second] = [...document.querySelectorAll<HTMLElement>(".mention-item")];
    expect(first.querySelector(".mention-name")?.textContent).toBe("개발자");
    expect(first.querySelector(".mention-task")?.textContent).toBe(task);
    expect(first.querySelector(".mention-task")?.getAttribute("title")).toBe(task);
    expect(first.querySelector(".mention-name")?.nextElementSibling?.classList.contains("mention-task")).toBe(true);
    expect(second.querySelector(".mention-task")).toBeNull();
  });
});
