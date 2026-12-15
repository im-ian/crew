/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, PlanUsage } from "../types";
import { PlanUsageButton } from "./PlanUsageBar";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

const calls = vi.hoisted(() => ({
  planUsage: vi.fn(),
  refreshPlanUsage: vi.fn(),
}));
vi.mock("../api", () => ({
  api: {
    planUsage: (clis: string[]) => calls.planUsage(clis),
    refreshPlanUsage: (clis: string[]) => calls.refreshPlanUsage(clis),
  },
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

const bot = (id: string, cmd: string) => ({ id, name: id, cmd: [cmd] }) as unknown as AgentInfo;
const reading = (cli: string, used: number): PlanUsage =>
  ({ cli, windows: [{ usedPercent: used, resetsAt: null, minutes: 10080 }], capturedAt: 1 }) as PlanUsage;

async function openModal() {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => root?.render(<PlanUsageButton agents={[bot("a", "claude"), bot("b", "codex")]} />));
  const gauge = host.querySelector<HTMLButtonElement>(".plan-usage-btn");
  await act(async () => gauge?.click());
}

const refreshButton = () => document.querySelector<HTMLButtonElement>(".plan-usage-refresh")!;
const modalText = () => document.querySelector(".plan-usage-modal")?.textContent ?? "";

beforeEach(() => {
  calls.planUsage.mockResolvedValue([reading("claude", 10), reading("codex", 20)]);
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  vi.clearAllMocks();
});

describe("the usage window's refresh", () => {
  it("asks every CLI again, spinning and held while it reads", async () => {
    let answer!: (v: { usage: PlanUsage[]; failed: string[] }) => void;
    calls.refreshPlanUsage.mockReturnValue(new Promise((r) => (answer = r)));
    await openModal();
    expect(modalText()).toContain("10%");
    expect(refreshButton().getAttribute("aria-label")).toBe("사용량 새로고침");

    await act(async () => refreshButton().click());
    expect(calls.refreshPlanUsage).toHaveBeenCalledWith(["claude", "codex"]);
    expect(refreshButton().disabled).toBe(true);
    expect(refreshButton().getAttribute("aria-label")).toBe("사용량을 읽는 중");
    expect(refreshButton().querySelector("svg")?.getAttribute("class")).toBe("spin");
    await act(async () => refreshButton().click());
    expect(calls.refreshPlanUsage).toHaveBeenCalledTimes(1);

    await act(async () => answer({ usage: [reading("claude", 55), reading("codex", 20)], failed: [] }));
    expect(refreshButton().disabled).toBe(false);
    expect(refreshButton().querySelector("svg")?.getAttribute("class")).toBeNull();
    expect(modalText()).toContain("55%");
    expect(document.querySelector("[role=alert]")).toBeNull();
  });

  it("shows a ring on the gauge while it reads, with the window closed, and picks the window up again", async () => {
    let answer!: (v: { usage: PlanUsage[]; failed: string[] }) => void;
    calls.refreshPlanUsage.mockReturnValue(new Promise((r) => (answer = r)));
    await openModal();
    const gauge = () => host!.querySelector<HTMLButtonElement>(".plan-usage-btn")!;
    expect(gauge().querySelector(".plan-usage-spin")).toBeNull();
    expect(gauge().getAttribute("aria-busy")).toBe("false");

    await act(async () => refreshButton().click());
    await act(async () => document.querySelector<HTMLButtonElement>(".plan-usage-modal .primary")?.click());
    expect(document.querySelector(".modal.open")).toBeNull();
    expect(gauge().querySelector(".plan-usage-spin")?.getAttribute("class")).toContain("spin");
    expect(gauge().getAttribute("aria-busy")).toBe("true");

    await act(async () => gauge().click());
    expect(document.querySelector(".modal.open")).not.toBeNull();
    expect(refreshButton().disabled).toBe(true);
    expect(refreshButton().getAttribute("aria-label")).toBe("사용량을 읽는 중");

    await act(async () => answer({ usage: [reading("claude", 55), reading("codex", 20)], failed: [] }));
    expect(gauge().querySelector(".plan-usage-spin")).toBeNull();
    expect(refreshButton().disabled).toBe(false);
  });

  it("fills the bar to the fullest window, grey under the warning mark and red from it", async () => {
    calls.planUsage.mockResolvedValue([reading("claude", 55), reading("codex", 20)]);
    await openModal();
    const bar = () => host!.querySelector<HTMLElement>(".plan-usage-bar");
    expect(bar()?.querySelector("i")?.style.width).toBe("55%");
    expect(bar()?.classList.contains("is-warn")).toBe(false);
    expect(host!.querySelector(".plan-usage-dot")).toBeNull();
  });

  it("turns the bar red at the warning mark, and draws none without a reading", async () => {
    calls.planUsage.mockResolvedValue([reading("claude", 87), reading("codex", 20)]);
    await openModal();
    const bar = () => host!.querySelector<HTMLElement>(".plan-usage-bar");
    expect(bar()?.querySelector("i")?.style.width).toBe("87%");
    expect(bar()?.classList.contains("is-warn")).toBe(true);
    act(() => root?.unmount());
    host?.remove();
    calls.planUsage.mockResolvedValue([]);
    await openModal();
    expect(bar()).toBeNull();
  });

  it("takes the ring off when the refresh fails", async () => {
    calls.refreshPlanUsage.mockRejectedValue(new Error("daemon"));
    await openModal();
    await act(async () => refreshButton().click());
    expect(host!.querySelector(".plan-usage-spin")).toBeNull();
  });

  it("keeps the last numbers and says which CLI it could not read", async () => {
    calls.refreshPlanUsage.mockResolvedValue({ usage: [reading("claude", 10), reading("codex", 20)], failed: ["codex"] });
    await openModal();
    await act(async () => refreshButton().click());
    expect(modalText()).toContain("10%");
    expect(document.querySelector("[role=alert]")?.textContent).toBe(
      "Codex 사용량을 새로 읽지 못했어요. 이전 값을 보여 줘요.",
    );
  });

  it("keeps the last numbers when the refresh itself fails", async () => {
    calls.refreshPlanUsage.mockRejectedValue(new Error("daemon"));
    await openModal();
    await act(async () => refreshButton().click());
    expect(modalText()).toContain("20%");
    expect(document.querySelector("[role=alert]")?.textContent).toBe(
      "사용량을 새로 읽지 못했어요. 이전 값을 보여 줘요.",
    );
    expect(refreshButton().disabled).toBe(false);
  });

  it("has the English words too", () => {
    expect(translate("en", "usage.refreshLabel")).toBe("Refresh usage");
    expect(translate("en", "usage.refreshFailed", { clis: "Codex" })).toBe(
      "Couldn't read Codex again. Showing the last numbers.",
    );
  });
});
