/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FileMenu } from "./components/FileMenu";
import { FILE_TRASHED, LOCKED_FILE, fileAt, fileAttrs, fileMenuItems, folderOf } from "./fileMenu";
import { translate } from "./i18n";
import { LONG_PRESS_TARGETS } from "./mobile";

const ko = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) => translate("ko", key, vars);

vi.mock("./LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

const calls: [string, Record<string, unknown>][] = [];
let trashAnswer: string | null = null;
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: Record<string, unknown>) => {
    calls.push([cmd, args]);
    // Tauri rejects with the command's own string.
    if (cmd === "trash_file" && trashAnswer) throw trashAnswer;
    if (cmd !== "resolve_file") return null;
    const path = String(args.path);
    return { path, state: path.includes("gone") ? "missing" : "exists" };
  }),
  convertFileSrc: (path: string) => `asset://localhost${encodeURI(path)}`,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const noop = () => {};
const on = { open: noop, openWith: noop, reveal: noop, copyPath: noop, copyName: noop, copyFolder: noop, attach: noop, trash: noop };
const labels = (over: Partial<Parameters<typeof fileMenuItems>[0]> = {}) =>
  fileMenuItems({ state: "exists", web: false, shows: true, canAttach: true, t: ko, on, ...over }).map((item) =>
    item.type === "action" ? (item.disabled ? `(${item.label})` : item.label) : "—",
  );

describe("a file's menu", () => {
  it("offers everything on the Mac, with the Trash last and red", () => {
    expect(labels()).toEqual([
      "열기", "외부 프로그램으로 열기", "—", "Finder에서 보기", "—",
      "경로 복사", "이름 복사", "폴더 경로 복사", "—", "채팅에 첨부", "—", "휴지통으로 이동",
    ]);
    const items = fileMenuItems({ state: "exists", web: false, shows: true, canAttach: true, t: ko, on });
    expect(items[items.length - 1]).toMatchObject({ danger: true });
  });

  it("locks or unlocks a file Crew keeps, above the Trash", () => {
    const toggle = noop;
    expect(labels({ lock: { locked: false, toggle } }).slice(-3)).toEqual(["잠그기", "—", "휴지통으로 이동"]);
    expect(labels({ lock: { locked: true, toggle } }).slice(-3)[0]).toBe("잠금 풀기");
    expect(labels({ state: "missing", lock: { locked: false, toggle } }).slice(-3)[0]).toBe("(잠그기)");
  });

  it("greys out the Trash of a locked file and says why", () => {
    const last = (locked: boolean) => {
      const items = fileMenuItems({ state: "exists", web: true, shows: true, canAttach: false, lock: { locked, toggle: noop }, t: ko, on });
      return items[items.length - 1];
    };
    expect(last(true)).toMatchObject({ disabled: true, title: "잠근 파일이에요. 잠금을 풀면 휴지통으로 옮길 수 있어요." });
    expect(last(false)).toMatchObject({ disabled: false });
    expect(last(false)).not.toHaveProperty("title");
  });

  it("keeps only the copies for a file that is gone or may not be shown", () => {
    for (const state of ["missing", "blocked"] as const) {
      expect(labels({ state })).toEqual([
        "(열기)", "(외부 프로그램으로 열기)", "—", "(Finder에서 보기)", "—",
        "경로 복사", "이름 복사", "폴더 경로 복사", "—", "(채팅에 첨부)", "—", "(휴지통으로 이동)",
      ]);
    }
  });

  it("leaves Finder and other apps out on a phone, and attach without a chat box", () => {
    expect(labels({ web: true, shows: false, canAttach: false })).toEqual([
      "열기", "—", "경로 복사", "이름 복사", "폴더 경로 복사", "—", "휴지통으로 이동",
    ]);
  });

  it("does not offer to open in Crew what Crew cannot show", () => {
    expect(labels({ shows: false })[0]).toBe("외부 프로그램으로 열기");
  });

  it("reads the file from the element pressed, or from the one around it", () => {
    const el = document.createElement("div");
    for (const [name, value] of Object.entries(fileAttrs({ path: "/w/a.ts", base: "/w", rel: "a.ts", line: 3 }))) {
      if (value !== undefined) el.setAttribute(name, String(value));
    }
    const inner = el.appendChild(document.createElement("span"));
    expect(fileAt(inner)).toEqual({ path: "/w/a.ts", base: "/w", rel: "a.ts", line: 3 });
    expect(fileAt(document.createElement("span"))).toBeNull();
    expect(folderOf("/w/x/a.ts")).toBe("/w/x");
    expect(folderOf("/a.ts")).toBe("/");
  });

  it("puts the written name above a phone menu", () => {
    const items = fileMenuItems({
      state: "exists", web: true, shows: true, canAttach: false, t: ko, on,
      name: "2026년_하반기_구매팀_이슈_접수_및_처리_현황_정리본_최종.xlsx",
    });
    expect(items[0]).toEqual({ type: "label", label: "2026년_하반기_구매팀_이슈_접수_및_처리_현황_정리본_최종.xlsx" });
    expect(items[1]).toEqual({ type: "sep" });
    expect(labels()[0]).toBe("열기");
  });

  it("opens on a held finger on a phone", () => {
    const el = document.createElement("button");
    el.setAttribute("data-file", "/w/a.ts");
    expect(el.closest(LONG_PRESS_TARGETS)).toBe(el);
  });
});

describe("the menu on the screen", () => {
  let root: Root | undefined;
  const notify = vi.fn();
  const attach = vi.fn();
  const openFile = vi.fn();

  function mount(path: string) {
    const host = document.body.appendChild(document.createElement("div"));
    const file = document.body.appendChild(document.createElement("button"));
    file.setAttribute("data-file", path);
    root = createRoot(host);
    act(() => root?.render(<FileMenu openFile={openFile} attach={() => attach} notify={notify} />));
    return file;
  }
  const rightClick = async (el: Element) => {
    const event = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 10, clientY: 10 });
    await act(async () => void el.dispatchEvent(event));
    return event;
  };
  const row = (label: string) =>
    [...document.querySelectorAll<HTMLButtonElement>(".file-menu button")].find((b) => b.textContent === label);
  const confirm = (label: string) =>
    [...document.querySelectorAll<HTMLButtonElement>(".file-trash button")].find((b) => b.textContent === label);
  const trashed = () => calls.filter(([cmd]) => cmd === "trash_file");

  afterEach(() => {
    act(() => root?.unmount());
    document.body.innerHTML = "";
    calls.length = 0;
    trashAnswer = null;
    vi.clearAllMocks();
  });

  it("asks before the Trash, and moves nothing on cancel", async () => {
    const file = mount("/w/notes.md");
    expect((await rightClick(file)).defaultPrevented).toBe(true);
    await act(async () => row("휴지통으로 이동")!.click());
    expect(document.querySelector(".file-trash")?.textContent).toContain("notes.md");
    expect(trashed()).toHaveLength(0);
    await act(async () => confirm("취소")!.click());
    expect(document.querySelector(".file-trash")).toBeNull();
    expect(trashed()).toHaveLength(0);
  });

  it("moves it once confirmed, and says which file went", async () => {
    const heard = vi.fn();
    window.addEventListener(FILE_TRASHED, heard);
    const file = mount("/w/notes.md");
    await rightClick(file);
    await act(async () => row("휴지통으로 이동")!.click());
    await act(async () => confirm("휴지통으로 이동")!.click());
    expect(trashed()).toEqual([["trash_file", { path: "/w/notes.md" }]]);
    expect((heard.mock.calls[0][0] as CustomEvent).detail).toBe("/w/notes.md");
    window.removeEventListener(FILE_TRASHED, heard);
  });

  it("says in Korean that a file locked since the menu opened stayed", async () => {
    trashAnswer = LOCKED_FILE;
    const file = mount("/w/notes.md");
    await rightClick(file);
    await act(async () => row("휴지통으로 이동")!.click());
    await act(async () => confirm("휴지통으로 이동")!.click());
    expect(notify).toHaveBeenCalledWith("잠근 파일이라 휴지통으로 옮기지 않았어요.", "error");
  });

  it("greys out what a missing file cannot do", async () => {
    await rightClick(mount("/w/gone.md"));
    for (const label of ["열기", "외부 프로그램으로 열기", "Finder에서 보기", "채팅에 첨부", "휴지통으로 이동"]) {
      expect(row(label)?.disabled, label).toBe(true);
    }
    expect(row("경로 복사")?.disabled).toBe(false);
  });

  it("opens, reveals and attaches the file, and Escape takes it down", async () => {
    const file = mount("/w/notes.md");
    await rightClick(file);
    await act(async () => row("열기")!.click());
    expect(openFile).toHaveBeenCalledWith(expect.objectContaining({ path: "/w/notes.md" }));
    expect(document.querySelector(".file-menu .ctx.open")).toBeNull();
    await rightClick(file);
    await act(async () => row("Finder에서 보기")!.click());
    expect(calls).toContainEqual(["reveal_path", { path: "/w/notes.md" }]);
    await rightClick(file);
    await act(async () => row("채팅에 첨부")!.click());
    expect(attach).toHaveBeenCalledWith("/w/notes.md");
    await rightClick(file);
    await act(async () => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
    expect(document.querySelector(".file-menu .ctx.open")).toBeNull();
  });

  it("puts the chip's full name at the top of a held-finger menu only", async () => {
    const file = mount("/tmp/uploads/a-sheet_png");
    file.setAttribute("data-file-label", "이슈_접수_구매팀 2차 20261223.xlsx");
    const held = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 4, clientY: 4 });
    (held as MouseEvent & { crewLongPress?: boolean }).crewLongPress = true;
    await act(async () => void file.dispatchEvent(held));
    expect(document.querySelector(".ctx-label")?.textContent).toBe("이슈_접수_구매팀 2차 20261223.xlsx");
    expect(document.querySelector(".ctx-label")?.tagName).toBe("DIV");
    await act(async () => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
    const click = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 4, clientY: 4 });
    await act(async () => void file.dispatchEvent(click));
    expect(document.querySelector(".ctx-label")).toBeNull();
  });

  it("leaves a right click elsewhere alone", async () => {
    mount("/w/notes.md");
    expect((await rightClick(document.body)).defaultPrevented).toBe(false);
  });
});
