/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { SettingsPane } from "./SettingsPane";

const versions = vi.hoisted(() => ({ daemon: "0.22.0" as string | null, page: "0.22.0" }));

vi.mock("../daemonVersion", async () => {
  const actual = await vi.importActual<typeof import("../daemonVersion")>("../daemonVersion");
  return {
    ...actual,
    pageVersion: () => versions.page,
    readDaemonVersion: () => Promise.resolve(versions.daemon),
  };
});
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
  return { ...actual, isWeb: () => true };
});

vi.stubGlobal("fetch", () => Promise.reject(new Error("no laptop")));
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
afterEach(() => {
  act(() => root?.unmount());
  document.body.innerHTML = "";
});

const noop = () => {};

async function openAbout() {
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
  await act(async () => {
    document.querySelector<HTMLElement>('[data-section="about"]')!.click();
  });
}

const note = () => document.querySelector(".set-row .set-note")!.textContent ?? "";

it("shows the Mac's version and no update control", async () => {
  versions.daemon = "0.22.0";
  versions.page = "0.22.0";
  await openAbout();
  const text = note();
  expect(text).toContain("현재 버전 0.22.0");
  expect(text).not.toContain("화면이에요");
  expect(text).toContain("휴대폰은 PC에 설치된 Crew 버전을 따라가요.");
  expect(text).toContain("PC에서 업데이트하면 휴대폰도 새 버전으로 바뀌어요.");
  expect(document.querySelector(".settings-action")).toBeNull();
  expect(document.body.textContent).not.toContain("업데이트 확인");
});

it("adds one line when the page the phone received is older", async () => {
  versions.daemon = "0.22.0";
  versions.page = "0.21.0";
  await openAbout();
  const text = note();
  expect(text).toContain("현재 버전 0.22.0");
  expect(text).toContain("이 휴대폰은 아직 0.21.0 화면이에요.");
  expect(text).toContain("새로 고침하면 PC 버전에 맞춰져요.");
  expect(document.querySelector(".settings-action")).toBeNull();
});
