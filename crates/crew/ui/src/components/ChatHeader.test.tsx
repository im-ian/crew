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

  it("shows the bot's own AI and the one answering for it as their logos alone, the sentence only for the pointer and readers", () => {
    const el = header(bot({ covered: { from: "grok", to: "claude" } }))!;
    expect(el.classList.contains("is-covered")).toBe(true);
    const logos = [...el.querySelectorAll(".cover-route .ai-logo")];
    expect(logos.map((l) => l.getAttribute("aria-label"))).toEqual(["Grok", "Claude"]);
    expect(logos.every((l) => l.querySelector("svg path"))).toBe(true);
    // The files' own <title> would add a tooltip over the header's.
    expect(el.querySelector("title")).toBeNull();
    // Logos only: no words beside them.
    expect(el.querySelector(".head-status-text")).toBeNull();
    expect(el.textContent?.trim()).toBe("");
    expect(el.title).toBe("Grok 한도가 차서 Claude가 대신 답하고 있어요");
    expect(el.getAttribute("aria-label")).toBe(el.title);
  });

  it("shows the logos alone on an API key, the key said only in the words for the pointer", () => {
    const el = header(bot({ covered: { from: "claude", to: "codex", via_key: "WORK_KEY" } }))!;
    const route = el.querySelector(".cover-route")!;
    expect([...route.children].map((c) => c.getAttribute("class"))).toEqual(["ai-logo", "cover-arrow", "ai-logo"]);
    expect(el.title).toBe("Claude 한도가 차서 Codex API 키로 대신 답하고 있어요");
  });

  it("names an AI with no logo in words", () => {
    const el = header(bot({ covered: { from: "gemini", to: "opencode" } }))!;
    expect([...el.querySelectorAll(".ai-logo.is-text")].map((l) => l.textContent)).toEqual(["Gemini", "OpenCode"]);
  });

  it("keeps the words of a state that says more than one", () => {
    const el = header(bot({ status: "idle", watch: [{ what: "PR 12 CI", since: Date.now() }] }))!;
    expect(el.classList.contains("is-watching")).toBe(true);
    expect(el.classList.contains("is-dot")).toBe(false);
    expect(el.querySelector(".head-status-text")?.textContent).toContain("PR 12 CI");
  });
});
