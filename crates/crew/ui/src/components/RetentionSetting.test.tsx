/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

let saved: string | null = "30";
let rows = 1234;
let refuse = false;
const set = vi.fn(async (keep: string, _cutoff: number | null) => {
  if (refuse) throw new Error("refused");
  saved = keep;
});
const preview = vi.fn(async (_keep: string) => ({ rows, chats: rows ? 3 : 0, cutoff: 1234 }));
vi.mock("../api", () => ({
  api: {
    getChatRetention: async () => saved,
    previewChatRetention: (keep: string) => preview(keep),
    setChatRetention: (keep: string, cutoff: number | null = null) => set(keep, cutoff),
  },
  errMsg: (e: unknown) => String(e),
}));

import { RetentionSetting, shortens } from "./RetentionSetting";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

async function mount() {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => root!.render(<RetentionSetting active />));
}
const button = (text: string) => Array.from(document.querySelectorAll("button")).find((b) => b.textContent === text);
const press = (text: string) => act(async () => button(text)!.click());
const chosen = () => host!.querySelector(".seg button.on")?.textContent;
const asked = () => document.querySelector(".confirm-over p")?.textContent;

beforeEach(() => {
  saved = "30";
  rows = 1234;
  refuse = false;
  set.mockClear();
  preview.mockClear();
});
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  document.body.innerHTML = "";
});

describe("Settings › Storage › chat retention", () => {
  it("shows the choices, the saved one picked, and what it does", async () => {
    await mount();
    expect([...host!.querySelectorAll(".seg button")].map((b) => b.textContent)).toEqual(["1일", "7일", "14일", "30일", "3달", "1년", "계속 보관"]);
    expect(chosen()).toBe("30일");
    expect(host!.textContent).toContain("기간이 지난 채팅은 자동으로 지워요. 지운 채팅은 되돌릴 수 없어요.");
  });

  it("says how much a shorter time deletes and waits for the answer", async () => {
    await mount();
    await press("7일");
    expect(preview).toHaveBeenCalledWith("7");
    expect(asked()).toBe("7일이 지난 채팅 1,234줄을 봇 3개의 채팅에서 지워요. 지운 채팅은 되돌릴 수 없어요.");
    expect(set).not.toHaveBeenCalled();
    await press("취소");
    expect(set).not.toHaveBeenCalled();
    expect(chosen()).toBe("30일");
    await press("7일");
    await press("줄이고 지우기");
    expect(set).toHaveBeenCalledWith("7", 1234);
    expect(chosen()).toBe("7일");
  });

  it("asks before shortening even when nothing is old enough yet", async () => {
    rows = 0;
    await mount();
    await press("14일");
    expect(asked()).toBe("지금 지워지는 채팅은 없어요. 앞으로 14일이 지난 채팅은 자동으로 지워요.");
    await press("줄이기");
    expect(set).toHaveBeenCalledWith("14", 1234);
  });

  it("applies a longer time at once", async () => {
    await mount();
    await press("계속 보관");
    expect(preview).not.toHaveBeenCalled();
    expect(set).toHaveBeenCalledWith("forever", null);
    expect(chosen()).toBe("계속 보관");
  });

  it("shows the daemon's choice again when it refuses one", async () => {
    await mount();
    // Changed on the phone since this pane read it.
    saved = "1";
    refuse = true;
    await press("계속 보관");
    expect(chosen()).toBe("1일");
    expect(host!.querySelector('[role="alert"]')!.textContent).toBe("Error: refused");
  });

  it("says a saved choice it cannot read deletes nothing, and asks before any period", async () => {
    saved = null;
    await mount();
    expect(chosen()).toBeUndefined();
    expect(host!.textContent).toContain("저장한 보관 기간을 읽지 못해서");
    await press("1년");
    expect(preview).toHaveBeenCalledWith("365");
    expect(set).not.toHaveBeenCalled();
  });

  it("counts only a shorter time as shortening", () => {
    expect(shortens("30", "14")).toBe(true);
    expect(shortens("30", "90")).toBe(false);
    expect(shortens("forever", "365")).toBe(true);
    expect(shortens(null, "365")).toBe(true);
    expect(shortens(null, "forever")).toBe(false);
  });
});
