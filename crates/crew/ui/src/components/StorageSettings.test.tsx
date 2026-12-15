/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { StorageCard, StorageReport } from "../types";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

const MB = 1024 * 1024;
const card = (id: StorageCard["id"], c: Partial<StorageCard> = {}): StorageCard => ({
  id, bytes: 0, files: 0, unused_files: 0, unused_bytes: 0, used_files: 0, used_bytes: 0, recent_files: 0, kept_files: 0, locked_files: 0, ...c,
});
const report: StorageReport = {
  cards: [
    card("images", { bytes: 29 * MB, files: 94, unused_files: 3, unused_bytes: 2 * MB, used_files: 73, used_bytes: 26 * MB, recent_files: 18 }),
    card("cards", { bytes: 8 * MB, files: 62, unused_files: 1, unused_bytes: MB, used_files: 40, used_bytes: 6 * MB }),
    card("attached", { bytes: MB, files: 3, used_files: 3, used_bytes: MB }),
    card("other"),
  ],
  removed_files: 0,
  removed_bytes: 0,
};
const storageFiles = vi.fn(async (purge: boolean, _card: string | null, _used: boolean, _days: number | null) =>
  purge ? { ...report, removed_files: 3, removed_bytes: 2 * MB } : report,
);
vi.mock("../api", () => ({
  api: { storageFiles: (p: boolean, c: string | null, u: boolean, d: number | null) => storageFiles(p, c, u, d) },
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

const tile = (id: string) => host!.querySelector<HTMLElement>(`li[data-card="${id}"]`)!;
const button = (text: string, within: ParentNode = document.body) =>
  Array.from(within.querySelectorAll("button")).find((b) => b.textContent === text)!;
const click = (el: Element) => act(async () => (el as HTMLElement).click());

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  storageFiles.mockClear();
});

describe("Settings › Storage", () => {
  it("shows the total and a card for each kind of file", async () => {
    await mount();
    expect(host!.querySelector(".storage-total")!.textContent).toBe("38 MBCrew가 보관한 파일 159개");
    expect(tile("images").textContent).toContain("미사용 파일 3개 · 2.0 MB");
    expect(tile("attached").textContent).toContain("지울 미사용 파일이 없어요.");
    expect(host!.querySelector(".storage-all")!.textContent).toBe("미사용 파일 4개 모두 지우기");
    expect(storageFiles).toHaveBeenCalledWith(false, null, false, null);
  });

  it("deletes one card's unused files, or all of them", async () => {
    await mount();
    await click(button("지우기", tile("cards")));
    expect(storageFiles).toHaveBeenLastCalledWith(true, "cards", false, null);
    expect(host!.textContent).toContain("3개(2.0 MB)를 지웠어요.");
    await click(button("미사용 파일 4개 모두 지우기"));
    expect(storageFiles).toHaveBeenLastCalledWith(true, null, false, null);
  });

  it("keeps the age chosen for what it deletes", async () => {
    await mount();
    await click(button("30일 지난 파일"));
    expect(storageFiles).toHaveBeenLastCalledWith(false, null, false, 30);
    await click(button("미사용 파일 4개 모두 지우기"));
    expect(storageFiles).toHaveBeenLastCalledWith(true, null, false, 30);
  });

  it("asks before deleting files that chats use", async () => {
    await mount();
    await click(tile("images").querySelector(".archive-act")!);
    await click(button("채팅에서 쓰는 파일까지 지우기…"));
    const dialog = document.querySelector(".storage-confirm")!;
    expect(dialog.textContent).toContain("붙여넣고 그린 이미지 76개(28 MB)를 지워요. 이 중 73개는 채팅에 있어서");
    expect(dialog.textContent).toContain("만든 지 하루 안 된 파일 18개는 남겨요.");
    expect(storageFiles).not.toHaveBeenCalledWith(true, expect.anything(), expect.anything(), expect.anything());
    await click(button("취소"));
    expect(document.querySelector(".storage-confirm")).toBeNull();

    await click(tile("images").querySelector(".archive-act")!);
    await click(button("채팅에서 쓰는 파일까지 지우기…"));
    await click(button("76개 지우기"));
    expect(storageFiles).toHaveBeenLastCalledWith(true, "images", true, null);
    expect(document.querySelector(".storage-confirm")).toBeNull();
  });

  it("says how many locked files stay, on the card and in the question", async () => {
    storageFiles.mockResolvedValueOnce({
      ...report,
      cards: report.cards.map((c) => (c.id === "images" ? { ...c, kept_files: 2 } : c)),
    });
    await mount();
    expect(tile("images").textContent).toContain("잠근 파일 2개는 남겨요.");
    expect(tile("cards").textContent).not.toContain("잠근 파일");
    await click(tile("images").querySelector(".archive-act")!);
    await click(button("채팅에서 쓰는 파일까지 지우기…"));
    expect(document.querySelector(".storage-confirm")!.textContent).toContain("잠근 파일 2개는 남겨요.");
  });
});
