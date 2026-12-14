/**
 * @vitest-environment happy-dom
 */
import { describe, expect, it, vi } from "vitest";
import { translate } from "./i18n";
import type { MenuEntry } from "./components/ContextMenu";
import { menuItems } from "./App";

type Crew = Parameters<typeof menuItems>[0];

function menu(id: string, locale: "ko" | "en" = "ko") {
  const crew = {
    ctx: { open: true, x: 0, y: 0, id, kind: "agent" },
    groups: [],
    agents: [{ id: "a", name: "설계자" }, { id: "r", name: "원격", remote: "acme" }],
    hideCtx: vi.fn(),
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
