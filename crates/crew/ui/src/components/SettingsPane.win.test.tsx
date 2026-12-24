/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { SettingsPane } from "./SettingsPane";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Record<string, string | number>) =>
    translate("ko", key, vars);
  return {
    useLocale: () => ({ locale: "ko", t, userName: "", setLocale: () => {}, setUserName: () => {} }),
    useT: () => t,
  };
});
vi.mock("../web", async () => {
  const actual = await vi.importActual<typeof import("../web")>("../web");
  return { ...actual, isWeb: () => false };
});

vi.stubGlobal("fetch", () => Promise.reject(new Error("no network")));
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
const agent = navigator.userAgent;
afterEach(() => {
  Object.defineProperty(navigator, "userAgent", { value: agent, configurable: true });
  localStorage.clear();
  act(() => root?.unmount());
  document.body.innerHTML = "";
});

const noop = () => {};

async function open(section?: string) {
  const host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () =>
    root!.render(
      <SettingsPane
        open
        theme="system"
        onTheme={noop}
        chatWidth={"full" as never}
        onChatWidth={noop}
        showTools
        onShowTools={noop}
        delivery="queue"
        onDelivery={noop}
        onClose={noop}
        onOpenSkills={noop}
        updater={{ busy: false, available: null, currentVersion: "1.0.0", error: "", check: noop } as never}
        onInstallUpdate={noop}
        remotes={[]}
        agents={[]}
        groups={[]}
        onSetRemote={async () => {}}
        onLeaveRemote={noop}
        onAddRemote={noop}
      />,
    ),
  );
  if (section) {
    await act(async () => {
      document.querySelector<HTMLElement>(`[data-section="${section}"]`)!.click();
    });
  }
}

it("names this PC and Windows on the Windows app", async () => {
  Object.defineProperty(navigator, "userAgent", {
    value: "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
    configurable: true,
  });
  localStorage.setItem("crew.font-family.code", "Pretendard");
  await open();
  expect(document.body.textContent ?? "").toContain("PC의 Crew 창");
  expect(document.body.textContent ?? "").not.toContain("Mac의 Crew 창");
  await act(async () => {
    document.querySelector<HTMLElement>('[data-section="display"]')!.click();
  });
  const text = document.body.textContent ?? "";
  expect(text).toContain("Windows 외관 설정을 따릅니다.");
  expect(text).toContain("이 PC에 있는 글꼴");
  expect(text).toContain("이 PC에 없는 글꼴: Pretendard");
  expect(text).not.toContain("맥 외관");
  expect(text).not.toContain("이 Mac");
});

it("keeps the Mac wording on the Mac app", async () => {
  Object.defineProperty(navigator, "userAgent", {
    value: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)",
    configurable: true,
  });
  await open();
  expect(document.body.textContent ?? "").toContain("Mac의 Crew 창");
  await act(async () => {
    document.querySelector<HTMLElement>('[data-section="display"]')!.click();
  });
  const text = document.body.textContent ?? "";
  expect(text).toContain("맥 외관 설정을 따릅니다.");
  expect(text).toContain("이 Mac에 있는 글꼴");
});

it("has no follow switch on the PC, and offers the way back on a changed row", async () => {
  await open("display");
  expect(document.querySelector("#settings-follow-pc")).toBeNull();
  expect(document.querySelector('[aria-label="기본값으로 되돌리기"]')).toBeNull();
  await act(async () => {
    document.querySelector<HTMLElement>('[aria-label="자간 키우기"]')!.click();
  });
  expect(localStorage.getItem("crew.letter-spacing")).toBe("0.01");
  await act(async () => {
    document.querySelector<HTMLElement>('[aria-label="기본값으로 되돌리기"]')!.click();
  });
  expect(localStorage.getItem("crew.letter-spacing")).not.toBe("0.01");
});
