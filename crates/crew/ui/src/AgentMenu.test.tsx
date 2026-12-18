/**
 * @vitest-environment happy-dom
 */
import { describe, expect, it, vi } from "vitest";
import { translate } from "./i18n";
import type { MenuEntry } from "./components/ContextMenu";
import { menuItems } from "./App";
import { api } from "./api";

type Crew = Parameters<typeof menuItems>[0];

function menu(id: string, locale: "ko" | "en" = "ko") {
  const crew = {
    ctx: { open: true, x: 0, y: 0, id, kind: "agent" },
    groups: [],
    agents: [
      { id: "a", name: "설계자" },
      { id: "r", name: "원격", remote: "acme" },
      { id: "k", name: "API 조사", sub: { made_by: "a" } },
    ],
    hideCtx: vi.fn(),
    openConfirm: vi.fn(),
    showToast: vi.fn(),
    openInfo: vi.fn(),
    itemGroupId: () => null,
  } as unknown as Crew;
  const renameBot = vi.fn();
  const t = ((key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate(locale, key, vars)) as Parameters<typeof menuItems>[3];
  const items = menuItems(crew, vi.fn(), renameBot, t, { on: false, split: vi.fn(), off: vi.fn() });
  const action = (label: string) =>
    items.find((i): i is Extract<MenuEntry, { type: "action" }> => i.type === "action" && i.label === label);
  return { crew, renameBot, items, action };
}

describe("a bot's menu in the sidebar", () => {
  it("renames it in its row and opens its info, first in the menu", () => {
    const { crew, renameBot, items, action } = menu("a");
    expect(items.slice(0, 2).map((i) => (i.type === "action" ? i.label : i.type))).toEqual(["이름 변경", "봇 정보"]);
    action("이름 변경")!.onClick();
    expect(renameBot).toHaveBeenCalledWith("a");
    expect(crew.hideCtx).toHaveBeenCalled();
    action("봇 정보")!.onClick();
    expect(crew.openInfo).toHaveBeenCalledWith("a");
  });

  it("says the same in English", () => {
    const { action } = menu("a", "en");
    expect(action("Rename")).toBeTruthy();
    expect(action("Bot info")).toBeTruthy();
  });

  it("has neither for a teammate's bot, which is not this PC's to rename", () => {
    const { action } = menu("r");
    expect(action("이름 변경")).toBeUndefined();
    expect(action("봇 정보")).toBeUndefined();
  });
});

describe("a sub bot's menu in the sidebar", () => {
  it("keeps it as a regular bot, or removes it now through the usual confirm", async () => {
    const keep = vi.spyOn(api, "keepSubBot").mockResolvedValue(undefined);
    const { crew, action } = menu("k");
    expect(action("봇 삭제")).toBeUndefined();
    action("지금 지우기")!.onClick();
    expect(crew.openConfirm).toHaveBeenCalledWith("k", "remove");
    action("계속 쓰기")!.onClick();
    expect(keep).toHaveBeenCalledWith("k");
    await Promise.resolve();
    await Promise.resolve();
    expect(crew.showToast).toHaveBeenCalledWith("API 조사를 일반 봇으로 남겼어요.", "ok", true);
    keep.mockRestore();
  });

  it("says when keeping fails", async () => {
    const keep = vi.spyOn(api, "keepSubBot").mockRejectedValue(new Error("no daemon"));
    const { crew, action } = menu("k", "en");
    action("Keep using")!.onClick();
    await Promise.resolve();
    await Promise.resolve();
    expect(crew.showToast).toHaveBeenCalledWith("The sub bot could not be made a regular bot. (no daemon)", "error");
    keep.mockRestore();
  });

  it("has neither for a bot nobody made", () => {
    const { action } = menu("a");
    expect(action("계속 쓰기")).toBeUndefined();
    expect(action("지금 지우기")).toBeUndefined();
    expect(action("봇 삭제")).toBeTruthy();
  });
});
