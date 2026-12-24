/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { readFileSync } from "node:fs";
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
    expect(el.title).toBe("Grok 한도가 차서 Claude가 대신 답하고 있어요.");
    expect(el.getAttribute("aria-label")).toBe(el.title);
  });

  it("shows the logos alone on an API key, the key said only in the words for the pointer", () => {
    const el = header(bot({ covered: { from: "claude", to: "codex", via_key: "WORK_KEY" } }))!;
    const route = el.querySelector(".cover-route")!;
    expect([...route.children].map((c) => c.getAttribute("class"))).toEqual(["ai-logo", "cover-arrow", "ai-logo"]);
    expect(el.title).toBe("Claude 한도가 차서 Codex API 키로 대신 답하고 있어요.");
  });

  it("names an AI with no logo in words", () => {
    const el = header(bot({ covered: { from: "gemini", to: "opencode" } }))!;
    expect([...el.querySelectorAll(".ai-logo.is-text")].map((l) => l.textContent)).toEqual(["Gemini", "OpenCode"]);
  });

  it("says a watch with the subagent badge, not with the words 백그라운드 작업 중", () => {
    const el = header(bot({ status: "idle", watch: [{ what: "PR 12 CI", since: Date.now() }] }));
    expect(el).toBeNull();
    const badge = host!.querySelector<HTMLElement>(".head-sub")!;
    expect(badge.classList.contains("is-running")).toBe(true);
    expect(badge.textContent).toBe("백그라운드 1개");
    expect(host!.textContent).not.toContain("백그라운드 작업 중");
  });
});

describe("the chat header's model chip", () => {
  const groups = [{ id: "g1", name: "Crew", collapsed: false, items: ["agent:dev"] }];
  function mount(agent: AgentInfo) {
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
    act(() =>
      root?.render(
        <ChatHeader
          currentAgent={agent}
          agents={[agent]}
          groups={groups}
          onOpenInfo={() => {}}
          onRenameAgent={() => {}}
        />,
      ),
    );
    return host;
  }
  const grok = (over: Partial<AgentInfo> = {}) => bot({ cmd: ["grok"], model: "grok-4", effort: "high", ...over });

  it("holds the AI's logo, the model and the effort, the group only under the pointer", () => {
    const el = mount(grok());
    const chip = el.querySelector<HTMLElement>(".head-chip")!;
    expect(chip.querySelector(".ai-logo")?.getAttribute("aria-label")).toBe("Grok");
    expect(chip.querySelector(".head-chip-model")?.textContent).toBe("grok-4");
    expect(chip.querySelector(".head-chip-effort")?.textContent).toBe("high");
    expect(chip.title).toBe("#Crew · Grok · grok-4 · effort high");
    expect(el.querySelector(".head-run")).toBeNull();
    expect(el.textContent).not.toContain("#Crew");
  });

  it("turns its edge while the bot works, in place of the dot", () => {
    const el = mount(grok({ status: "working" }));
    const chip = el.querySelector<HTMLElement>(".head-chip")!;
    expect(chip.classList.contains("is-working")).toBe(true);
    expect(el.querySelector(".head-status")).toBeNull();
    expect(chip.querySelector(".sr-only")?.textContent).toBe("작업 중");
  });

  it("names the AI answering for it while covered, with both logos and the reason under the pointer", () => {
    const el = mount(grok({ covered: { from: "grok", to: "claude" } }));
    const chip = el.querySelector<HTMLElement>(".head-chip")!;
    expect(chip.classList.contains("is-covered")).toBe(true);
    const logos = [...chip.querySelectorAll(".cover-route .ai-logo")].map((l) => l.getAttribute("aria-label"));
    expect(logos).toEqual(["Grok", "Claude"]);
    // grok-4 is not what runs now; the cover's model is set in the AI list.
    expect(chip.querySelector(".head-chip-model")?.textContent).toBe("Claude");
    expect(chip.textContent).not.toContain("grok-4");
    expect(chip.title).toBe("Grok 한도가 차서 Claude가 대신 답하고 있어요.");
    expect(el.querySelector(".head-status")).toBeNull();
  });

  it("turns while covered too", () => {
    const chip = mount(grok({ status: "working", covered: { from: "grok", to: "claude" } })).querySelector(".head-chip")!;
    expect([...chip.classList]).toEqual(expect.arrayContaining(["is-covered", "is-working"]));
  });

  it("leaves other states their own mark beside it", () => {
    const el = mount(grok({ status: "blocked" }));
    expect(el.querySelector(".head-chip")?.classList.contains("is-working")).toBe(false);
    expect(el.querySelector(".head-status.is-blocked")).not.toBeNull();
  });

  it("is not shown for a teammate's bot, which keeps its connection line", () => {
    const el = mount(grok({ remote: { owner: "a", pc: "b" } } as unknown as Partial<AgentInfo>));
    expect(el.querySelector(".head-chip")).toBeNull();
  });
});

describe("the chip's turning edge", () => {
  const css = readFileSync(`${process.cwd()}/src/styles.css`, "utf8");
  it("turns by transform alone, so the compositor runs it", () => {
    const frames = /@keyframes head-chip-turn\s*\{([\s\S]*?)\n\}/.exec(css)?.[1] ?? "";
    expect(frames).toContain("transform:");
    expect(frames.replace(/transform:[^;]*;/g, "")).not.toMatch(/[a-z-]+\s*:/);
  });
  it("stands still, fully lit, when motion is reduced", () => {
    const rule = /@media \(prefers-reduced-motion: reduce\) \{\s*\.head-chip\.is-working::before \{([^}]*)\}/.exec(css)?.[1] ?? "";
    expect(rule).toContain("animation: none");
  });
});
