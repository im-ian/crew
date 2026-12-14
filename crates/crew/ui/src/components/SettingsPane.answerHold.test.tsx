/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { SettingsPane } from "./SettingsPane";

const daemon = vi.hoisted(() => ({
  hold: { enabled: true, secs: 10 },
  refuse: false,
  writes: [] as unknown[],
}));
vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Record<string, string | number>) => translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t, userName: "", setLocale: () => {}, setUserName: () => {} }), useT: () => t };
});
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args?: { enabled: boolean; secs: number }) => {
    if (cmd === "get_answer_hold") return { ...daemon.hold };
    if (cmd === "set_answer_hold") {
      if (daemon.refuse) throw new Error("away");
      daemon.writes.push(args);
    }
    return null;
  }),
  convertFileSrc: (p: string) => p,
}));
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
afterEach(() => {
  act(() => root?.unmount());
  document.body.innerHTML = "";
});

const noop = () => {};
const block = () => document.querySelector<HTMLElement>(".answer-hold")!;
const toggle = () => block().querySelector<HTMLInputElement>('input[role="switch"]')!;
const picked = () => block().querySelector(".seg button.on")?.textContent;
const click = (el: HTMLElement) => act(async () => el.click());

async function openChat() {
  const host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () =>
    root!.render(
      <SettingsPane open theme="system" onTheme={noop} chatWidth={"full" as never} onChatWidth={noop} showTools onShowTools={noop} delivery="queue" onDelivery={noop} onClose={noop} onOpenSkills={noop} updater={{ busy: false, available: null, currentVersion: "1.0.0", error: "", check: noop } as never} onInstallUpdate={noop} remotes={[]} agents={[]} groups={[]} onSetRemote={async () => {}} onLeaveRemote={noop} onAddRemote={noop} />,
    ),
  );
  await click(document.querySelector<HTMLElement>('[data-section="chat"]')!);
}

it("shows the daemon's answer wait and writes what the user changes", async () => {
  daemon.hold = { enabled: true, secs: 5 };
  await openChat();
  expect(toggle().checked).toBe(true);
  expect(picked()).toBe("5초");
  expect(block().textContent).toContain("5초 뒤에 전달합니다");

  await click([...block().querySelectorAll<HTMLElement>(".seg button")].find((b) => b.textContent === "3초")!);
  expect(picked()).toBe("3초");

  // Off: the length folds away, out of reach, and is kept for next time.
  await click(toggle());
  expect(block().classList.contains("is-on")).toBe(false);
  expect(block().querySelector(".answer-hold-fold")?.hasAttribute("inert")).toBe(true);
  expect(block().textContent).toContain("바로 전달합니다");
  expect(daemon.writes).toEqual([
    { enabled: true, secs: 3 },
    { enabled: false, secs: 3 },
  ]);

  // A change the daemon did not take is taken back.
  daemon.refuse = true;
  await click(toggle());
  expect(toggle().checked).toBe(false);
});
