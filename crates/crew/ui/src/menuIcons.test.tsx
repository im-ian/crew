/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { menuItems } from "./App";
import { ContextMenu, type MenuEntry, type MenuIcon } from "./components/ContextMenu";
import { fileMenuItems } from "./fileMenu";
import { translate } from "./i18n";
import * as icons from "./icons";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

type Crew = Parameters<typeof menuItems>[0];
type Row = Exclude<MenuEntry, { type: "sep" } | { type: "label" }>;
const t = ((key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
  translate("ko", key, vars)) as Parameters<typeof menuItems>[3];

function phone(on: boolean) {
  window.matchMedia = ((q: string) => ({
    matches: on && q.includes("max-width"), media: q, addEventListener() {}, removeEventListener() {},
  })) as never;
}

function side(kind: string, id = "a", split = false): MenuEntry[] {
  const crew = {
    ctx: { open: true, x: 0, y: 0, id, kind },
    groups: [{ id: "g1", name: "Crew", lead: "lead", items: [] }, { id: "g2", name: "기획", items: [] }],
    agents: [{ id: "a", name: "설계자" }, { id: "lead", name: "대표" }, { id: "r", name: "원격", remote: "acme" }, { id: "k", name: "조사", sub: { made_by: "a" } }],
    itemGroupId: () => "g1",
  } as unknown as Crew;
  return menuItems(crew, vi.fn(), vi.fn(), t, { on: split, split: vi.fn(), off: vi.fn() });
}

const noop = () => {};
const on = { open: noop, openWith: noop, reveal: noop, copyPath: noop, copyName: noop, copyFolder: noop, attach: noop, trash: noop };
const file = (locked: boolean, web = false) =>
  fileMenuItems({ state: "exists", web, shows: true, canAttach: true, lock: { locked, toggle: noop }, name: "표.csv", t, on });

function menus(): Record<string, MenuEntry[]> {
  phone(true);
  const groupPhone = side("group", "g1");
  phone(false);
  return {
    split: side("split", "a", true), create: side("create"), group: side("group", "g1"), groupPhone,
    bot: side("agent"), lead: side("agent", "lead"), sub: side("agent", "k"), remote: side("agent", "r"),
    file: file(false), fileLocked: file(true), fileWeb: file(false, true),
  };
}

const rows = (items: MenuEntry[]) => items.filter((i): i is Row => i.type === "action" || i.type === "sub");

afterEach(() => {
  document.body.innerHTML = "";
});

describe("the icons of the right-click menus", () => {
  it("are on every row", () => {
    for (const [name, items] of Object.entries(menus())) {
      expect(rows(items).filter((r) => !r.icon).map((r) => r.label), name).toEqual([]);
    }
  });

  it("are left out only of a list of names, and then of all its rows", () => {
    const move = rows(menus().bot).find((r) => r.type === "sub") as Extract<Row, { type: "sub" }>;
    expect(rows(move.items).map((r) => [r.label, r.icon])).toEqual([["기획", null], ["그룹에서 빼기", null]]);
    // Another list that says null belongs in the check above.
    const sources = import.meta.glob("./**/*.{ts,tsx}", { query: "?raw", import: "default", eager: true }) as Record<string, string>;
    const nulls = Object.entries(sources).flatMap(([path, text]) =>
      path.includes(".test.") ? [] : [...text.matchAll(/\bicon: null\b/g)].map(() => path),
    );
    expect(nulls).toEqual(["./App.tsx", "./App.tsx"]);
  });

  it("are the same for the same words in every menu", () => {
    const seen = new Map<string, MenuIcon>();
    for (const items of Object.values(menus())) {
      for (const r of rows(items)) {
        if (seen.has(r.label)) expect(r.icon, r.label).toBe(seen.get(r.label));
        seen.set(r.label, r.icon);
      }
    }
    expect(seen.get("봇 삭제")).toBe(icons.Trash2);
    expect(seen.get("그룹 삭제")).toBe(icons.Trash2);
    expect(seen.get("봇 보관")).toBe(seen.get("그룹 보관"));
    // What the press does, not how it is now.
    expect(seen.get("잠그기")).toBe(icons.Lock);
    expect(seen.get("잠금 풀기")).toBe(icons.LockOpen);
  });

  it("stand before the words, hidden from a screen reader, on a row with a submenu too", () => {
    const host = document.body.appendChild(document.createElement("div"));
    const root = createRoot(host);
    act(() => root.render(<ContextMenu open x={0} y={0} items={menus().bot} />));
    const buttons = [...host.querySelectorAll<HTMLElement>(".ctx.open > button, .ctx.open > .ctx-sub > button")];
    expect(buttons.length).toBe(rows(menus().bot).length);
    for (const b of buttons) {
      const first = b.firstElementChild!;
      expect(first.className, b.textContent!).toBe("ctx-ico");
      expect(first.getAttribute("aria-hidden")).toBe("true");
      expect(first.querySelector("svg")?.getAttribute("width")).toBe("14");
    }
    expect(host.querySelectorAll(".nested .ctx-ico").length).toBe(0);
    act(() => root.unmount());
  });
});
