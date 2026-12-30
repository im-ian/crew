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
const click = (el: HTMLElement) => act(async () => el.click());

async function openChat(
  onShowTools: (on: boolean) => void = noop,
  typeToQuote = false,
  onTypeToQuote: (on: boolean) => void = noop,
) {
  const host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () =>
    root!.render(
      <SettingsPane open theme="system" onTheme={noop} chatWidth={"full" as never} onChatWidth={noop} showTools onShowTools={onShowTools} delivery="queue" onDelivery={noop} typeToQuote={typeToQuote} onTypeToQuote={onTypeToQuote} onClose={noop} onOpenSkills={noop} updater={{ busy: false, available: null, currentVersion: "1.0.0", error: "", check: noop } as never} onInstallUpdate={noop} remotes={[]} agents={[]} groups={[]} onSetRemote={async () => {}} onLeaveRemote={noop} onAddRemote={noop} />,
    ),
  );
  await click(document.querySelector<HTMLElement>('[data-section="chat"]')!);
}

const titles = () => [...document.querySelectorAll(".set-group-title")].map((h) => h.textContent);
const row = (name: string) =>
  [...document.querySelectorAll<HTMLElement>(".set-row")].find((r) => r.querySelector(".set-name")?.textContent === name)!;

it("groups the chat settings in boxes, each control at its row's end", async () => {
  await openChat();
  expect(titles()).toEqual(["메시지 보내기", "입력칸", "대화 표시"]);
  // Skills is a box of one row and needs no title of its own.
  expect(row("스킬").closest(".set-group")?.querySelector(".set-group-title")).toBeNull();
  // The choices sit in the head line beside the name, the note under them.
  const delivery = row("작업 중에 보낸 메시지");
  expect(delivery.querySelector(":scope > .set-head > .set-ctl > .seg")).not.toBeNull();
  expect(delivery.querySelector(":scope > .set-note")).not.toBeNull();
  // The wait folds out inside the same box as its switch.
  expect(row("대기 시간").closest(".set-box")).toBe(row("답 보내기 전 대기").closest(".set-box"));
});

it("puts type-to-quote in sending, off until it is turned on", async () => {
  const onTypeToQuote = vi.fn();
  await openChat(noop, false, onTypeToQuote);
  const quote = row("고른 글에 바로 답장 쓰기");
  expect(quote.closest(".set-group")?.querySelector(".set-group-title")?.textContent).toBe("메시지 보내기");
  const sw = quote.querySelector<HTMLInputElement>('input[role="switch"]')!;
  expect(sw.checked).toBe(false);
  expect(sw.title).toBe("꺼짐");
  expect(quote.textContent).toContain("채팅 글을 드래그한 뒤 글자를 치면, 그 글을 인용하고 입력창에 바로 써요.");
  await click(sw);
  expect(onTypeToQuote).toHaveBeenCalledWith(true);
});

it("turns tool calls on and off with a switch, not a row of two choices", async () => {
  const onShowTools = vi.fn();
  await openChat(onShowTools);
  const tools = row("도구 호출 보기");
  expect(tools.querySelector(".seg")).toBeNull();
  const sw = tools.querySelector<HTMLInputElement>('input[role="switch"]')!;
  expect(sw.checked).toBe(true);
  expect(sw.title).toBe("켜짐");
  await click(tools.querySelector<HTMLElement>("label.set-name")!);
  expect(onShowTools).toHaveBeenCalledWith(false);
});
