/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo } from "../types";
import { ChatHeader } from "./ChatHeader";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});
vi.mock("../api", () => ({ api: new Proxy({}, { get: () => () => Promise.resolve(null) }) }));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
if (!("ResizeObserver" in globalThis)) {
  (globalThis as { ResizeObserver?: unknown }).ResizeObserver = class {
    observe() {}
    disconnect() {}
  };
}

let root: Root | undefined;
let host: HTMLDivElement | undefined;
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
});

const bot = (over: Partial<AgentInfo>) =>
  ({ id: "dev", name: "개발자", status: "idle", cmd: [], cwd: "", routines: [], ...over }) as unknown as AgentInfo;

function header(agent: AgentInfo) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() =>
    root?.render(
      <ChatHeader
        currentAgent={agent}
        agents={[agent]}
        groups={[]}
        onOpenInfo={() => {}}
        onRenameAgent={() => {}}
      />,
    ),
  );
  return host.querySelector<HTMLElement>(".head-status:not(.is-waiting)");
}

describe("the chat header's status", () => {
  it.each([
    ["working", "작업 중"],
    ["exited", translate("ko", "header.statusExited")],
    ["blocked", translate("ko", "header.statusBlocked")],
  ] as const)("shows %s as the dot alone, the word only for the pointer and readers", (status, word) => {
    const el = header(bot({ status }))!;
    expect(el.classList.contains("is-dot")).toBe(true);
    expect(el.textContent).toBe("");
    expect(el.title).toBe(word);
    expect(el.getAttribute("aria-label")).toBe(word);
  });

  it("keeps the words of a state that says more than one", () => {
    const el = header(bot({ status: "idle", watch: [{ what: "PR 12 CI", since: Date.now() }] }))!;
    expect(el.classList.contains("is-watching")).toBe(true);
    expect(el.classList.contains("is-dot")).toBe(false);
    expect(el.querySelector(".head-status-text")?.textContent).toContain("PR 12 CI");
  });
});
