/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { Routine } from "../types";
import { RoutinesModal } from "./RoutinesModal";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const routine = (over: Partial<Routine> = {}): Routine => ({
  id: "r1",
  name: "아침 점검",
  prompt: "상태 확인",
  schedule: "0 9 * * *",
  enabled: true,
  ...over,
});

let host: HTMLDivElement;
let root: Root;

beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

function show(r: Routine, onSkip = vi.fn(async () => {})) {
  act(() => {
    root.render(
      <RoutinesModal
        open
        agent={{ id: "bot", routines: [r] }}
        onToggle={async () => {}}
        onSkip={onSkip}
        onDelete={async () => {}}
        onRun={async () => {}}
      />,
    );
  });
  return onSkip;
}

describe("RoutinesModal skip switch", () => {
  it("is off by default and says what it does", () => {
    show(routine());
    const sw = host.querySelector<HTMLInputElement>(".routine-skip input[role=switch]")!;
    expect(sw.checked).toBe(false);
    expect(host.textContent).toContain("이전 실행 중이면 건너뛰기");
    expect(host.textContent).not.toContain("마지막 실행: 건너뜀");
  });

  it("turns on with the routine's choice and reports a change", () => {
    const onSkip = show(routine({ skip_if_running: true }));
    const sw = host.querySelector<HTMLInputElement>(".routine-skip input[role=switch]")!;
    expect(sw.checked).toBe(true);
    act(() => sw.click());
    expect(onSkip).toHaveBeenCalledWith(expect.objectContaining({ id: "r1" }), false);
  });

  it("shows when the last run was skipped", () => {
    show(routine({ skip_if_running: true, last_skipped: true }));
    expect(host.textContent).toContain("마지막 실행: 건너뜀(이전 실행 중)");
  });
});
