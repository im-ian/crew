/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AskImageCache } from "../types";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

const MB = 1024 * 1024;
const stats = (s: Partial<AskImageCache>): AskImageCache => ({ bytes: 0, files: 0, open_bytes: 0, open_files: 0, ...s });
const askImageCache = vi.fn(async (purge: boolean, _days: number | null) =>
  purge ? stats({ bytes: 2 * MB, files: 2, open_bytes: 2 * MB, open_files: 2, removed_files: 3, removed_bytes: 3 * MB }) : stats({ bytes: 5 * MB, files: 5, open_bytes: 2 * MB, open_files: 2 }),
);
const hiddenMediaCache = vi.fn(async (purge: boolean, _days: number | null) =>
  purge ? stats({ removed_files: 4, removed_bytes: 12 * MB }) : stats({ bytes: 12 * MB, files: 4 }),
);
vi.mock("../api", () => ({
  api: {
    askImageCache: (p: boolean, d: number | null) => askImageCache(p, d),
    hiddenMediaCache: (p: boolean, d: number | null) => hiddenMediaCache(p, d),
  },
  errMsg: (e: unknown) => String(e),
}));

import { StorageSettings } from "./StorageSettings";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

async function mount() {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(<StorageSettings active />);
  });
  return host;
}

const row = (id: string) => host!.querySelector<HTMLElement>(`[data-cache="${id}"]`)!;

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  askImageCache.mockClear();
  hiddenMediaCache.mockClear();
});

describe("Settings › Storage", () => {
  it("lists each of Crew's stores with what it takes", async () => {
    await mount();
    const ask = row("asks");
    expect(ask.querySelector(".field")?.textContent).toBe("질문 첨부");
    expect(ask.querySelector(".ask-image-size")?.textContent).toBe("5.0 MB · 5개");
    expect(ask.textContent).toContain("답을 기다리는 카드의 2개(2.0 MB)는 지우지 않아요.");
    const copies = row("hidden-media");
    expect(copies.querySelector(".field")?.textContent).toBe("숨김 폴더 이미지 사본");
    expect(copies.querySelector(".ask-image-size")?.textContent).toBe("12 MB · 4개");
    expect(copies.textContent).toContain("지워도 대화에서 다시 보면 새로 만들어요.");
    const options = Array.from(copies.querySelectorAll("option")).map((o) => o.textContent);
    expect(options).toEqual(["전부", "30일 지난 것만"]);
    expect(askImageCache).toHaveBeenCalledWith(false, null);
    expect(hiddenMediaCache).toHaveBeenCalledWith(false, null);
  });

  it("clears one store, all of it or only what is older than 30 days", async () => {
    await mount();
    const copies = row("hidden-media");
    const button = copies.querySelector("button")!;
    await act(async () => button.click());
    expect(hiddenMediaCache).toHaveBeenLastCalledWith(true, null);
    expect(askImageCache).not.toHaveBeenCalledWith(true, expect.anything());
    expect(copies.textContent).toContain("4개(12 MB)를 지웠어요.");
    expect(copies.querySelector(".ask-image-size")?.textContent).toBe("저장된 사본이 없어요.");
    expect(button.disabled).toBe(true);

    const ask = row("asks");
    const select = ask.querySelector("select")!;
    await act(async () => {
      select.value = "old";
      select.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await act(async () => ask.querySelector("button")!.click());
    expect(askImageCache).toHaveBeenLastCalledWith(true, 30);
    expect(ask.textContent).toContain("3개(3.0 MB)를 지웠어요.");
    // Only the pictures of cards still waiting are left: nothing to clear.
    expect(ask.querySelector("button")!.disabled).toBe(true);
  });
});
