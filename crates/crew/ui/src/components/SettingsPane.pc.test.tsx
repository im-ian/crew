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
  return { ...actual, isWeb: () => true };
});

vi.stubGlobal("fetch", () => Promise.reject(new Error("no pc")));
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
afterEach(() => {
  act(() => root?.unmount());
  document.body.innerHTML = "";
});

const noop = () => {};

async function open(section?: string, typeToQuote = false) {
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
        typeToQuote={typeToQuote}
        onTypeToQuote={noop}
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

it("calls the computer a PC on the phone's general page", async () => {
  await open();
  const text = document.body.textContent ?? "";
  expect(text).toContain("PC의 Crew 창");
  expect(text).not.toContain("Mac의");
  expect(text).not.toContain("노트북");
});

it("hides type-to-quote on the phone site", async () => {
  await open("chat", true);
  expect(document.body.textContent ?? "").not.toContain("고른 글에 바로 답장 쓰기");
  expect(document.body.textContent ?? "").toContain("작업 중에 보낸 메시지");
});

it("calls the computer a PC on the phone's display page", async () => {
  await open("display");
  const text = document.body.textContent ?? "";
  expect(text).toContain("PC 설정을 따라요");
  expect(text).toContain("PC의 Crew에서");
  expect(text).toContain("이 휴대폰의 외관 설정을 따라요.");
  expect(text).toContain("이 PC에 있는 글꼴");
  expect(text).not.toContain("노트북");
  expect(text).not.toContain("이 Mac");
  expect(text).not.toContain("맥 외관");
});

const fold = () => document.querySelector(".answer-hold-fold")!;

it("folds a phone's three rows away under the switch until it is turned off", async () => {
  localStorage.clear();
  await open("display");
  const follow = document.querySelector<HTMLInputElement>("#settings-follow-pc")!;
  expect(follow.checked).toBe(true);
  expect(fold().hasAttribute("inert")).toBe(true);
  expect(fold().getAttribute("aria-hidden")).toBe("true");
  expect(fold().querySelector("#settings-tracking")).not.toBeNull();
  await act(async () => follow.click());
  expect(follow.checked).toBe(false);
  expect(fold().hasAttribute("inert")).toBe(false);
});
