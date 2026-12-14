/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { blank, commit, placePicture, redo, undo, type Item } from "../drawModel";
import { translate } from "../i18n";
import type { AgentInfo } from "../types";
import { Composer } from "./Composer";
import { DrawPad } from "./DrawPad";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

const saveUpload = vi.fn(async (name: string, _data: string) => `/tmp/up/${name}`);
vi.mock("../api", async (load) => {
  const real = await load<typeof import("../api")>();
  return { ...real, api: { ...real.api, saveUpload: (n: string, d: string) => saveUpload(n, d) } };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

/** A 2D context that takes every call and draws nothing. */
function fakeContext(canvas: HTMLCanvasElement) {
  return new Proxy(
    { canvas, getTransform: () => ({}) },
    {
      get(target, key) {
        if (key in target) return (target as Record<string | symbol, unknown>)[key];
        return () => {};
      },
      set() {
        return true;
      },
    },
  );
}

/** Pictures load at once, at the size the test asks for. */
let pictureSize = { w: 1000, h: 500 };
class FakeImage {
  onload: (() => void) | null = null;
  onerror: (() => void) | null = null;
  naturalWidth = 0;
  naturalHeight = 0;
  width = 0;
  height = 0;
  set src(_v: string) {
    this.naturalWidth = this.width = pictureSize.w;
    this.naturalHeight = this.height = pictureSize.h;
    setTimeout(() => this.onload?.(), 0);
  }
}

beforeEach(() => {
  saveUpload.mockClear();
  pictureSize = { w: 1000, h: 500 };
  vi.stubGlobal("Image", FakeImage);
  vi.stubGlobal("requestAnimationFrame", (fn: FrameRequestCallback) => {
    fn(0);
    return 0;
  });
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(function (this: HTMLCanvasElement) {
    return fakeContext(this) as never;
  });
  HTMLCanvasElement.prototype.toBlob = function (cb: BlobCallback) {
    cb(new Blob(["png"], { type: "image/png" }));
  };
  vi.spyOn(HTMLCanvasElement.prototype, "getBoundingClientRect").mockReturnValue({
    left: 0, top: 0, width: 600, height: 400, right: 600, bottom: 400, x: 0, y: 0, toJSON() {},
  } as DOMRect);
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const tool = (id: string) => document.querySelector<HTMLButtonElement>(`.draw-btn[data-tool="${id}"]`)!;
const button = (label: string) => document.querySelector<HTMLButtonElement>(`.draw-sheet button[aria-label="${label}"]`)!;
const canvas = () => document.querySelector<HTMLCanvasElement>(".draw-canvas")!;
const attachButton = () =>
  [...document.querySelectorAll<HTMLButtonElement>(".draw-foot button")].find((b) => b.textContent === "첨부")!;

function key(k: string, more: KeyboardEventInit = {}) {
  act(() => {
    window.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...more }));
  });
}

function pointer(type: string, x: number, y: number) {
  const ev = new MouseEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, button: 0 });
  Object.assign(ev, { pointerId: 1, pointerType: "mouse" });
  act(() => {
    canvas().dispatchEvent(ev);
  });
}

function stroke(from: [number, number], to: [number, number]) {
  pointer("pointerdown", ...from);
  pointer("pointermove", (from[0] + to[0]) / 2, (from[1] + to[1]) / 2);
  pointer("pointermove", ...to);
  pointer("pointerup", ...to);
}

async function pasteImage(file = new File(["img"], "shot.png", { type: "image/png" })) {
  const ev = new Event("paste", { bubbles: true, cancelable: true });
  Object.defineProperty(ev, "clipboardData", { value: { files: [file], getData: () => "" } });
  await act(async () => {
    window.dispatchEvent(ev);
  });
  for (let i = 0; i < 30 && attachButton().disabled; i++) {
    await act(async () => {
      await new Promise((r) => setTimeout(r, 5));
    });
  }
}

const mac = /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
const mod = mac ? { metaKey: true } : { ctrlKey: true };

describe("the drawing model", () => {
  const dot: Item = { kind: "stroke", tool: "pen", color: "#000", width: 2, points: [1, 1] };

  it("steps back and forward through changes, and a new change drops what was undone", () => {
    let h = commit(blank(), { ...blank().now, items: [dot] });
    h = commit(h, { ...h.now, items: [dot, dot] });
    h = undo(h);
    expect(h.now.items).toHaveLength(1);
    h = redo(h);
    expect(h.now.items).toHaveLength(2);
    h = undo(undo(h));
    expect(h.now.items).toHaveLength(0);
    expect(undo(h)).toBe(h);
    h = commit(h, { ...h.now, items: [dot] });
    expect(h.future).toHaveLength(0);
    expect(redo(h)).toBe(h);
  });

  it("gives an empty page a picture's shape, and fits a picture into a page in use", () => {
    const empty = blank().now;
    const big = placePicture(empty, 4000, 2000);
    expect([big.page.w, big.page.h]).toEqual([1800, 900]);
    expect([big.x, big.y, big.w, big.h]).toEqual([0, 0, 1800, 900]);
    const used = { ...empty, items: [dot] };
    const fit = placePicture(used, 4000, 2000);
    expect(fit.page).toBe(used);
    expect(fit.w).toBe(1080);
    expect(fit.x).toBe(60);
    const small = placePicture(used, 200, 100);
    expect([small.w, small.h]).toEqual([200, 100]);
  });
});

describe("DrawPad", () => {
  it("switches tools by button and by key, and says the key in the tooltip", () => {
    mount(<DrawPad onCancel={vi.fn()} onAttach={vi.fn()} />);
    expect(tool("pen").getAttribute("aria-pressed")).toBe("true");
    expect(tool("highlighter").title).toBe("형광펜 (H)");
    act(() => tool("eraser").click());
    expect(tool("eraser").getAttribute("aria-pressed")).toBe("true");
    expect(tool("pen").getAttribute("aria-pressed")).toBe("false");
    key("r");
    expect(tool("rect").getAttribute("aria-pressed")).toBe("true");
    key("a");
    expect(tool("arrow").getAttribute("aria-pressed")).toBe("true");
    // A key with ⌘ is not a tool.
    key("p", mod);
    expect(tool("arrow").getAttribute("aria-pressed")).toBe("true");
  });

  it("undoes and redoes a stroke with the buttons and the keys", () => {
    mount(<DrawPad onCancel={vi.fn()} onAttach={vi.fn()} />);
    expect(button("실행 취소").disabled).toBe(true);
    expect(attachButton().disabled).toBe(true);
    stroke([10, 10], [100, 80]);
    expect(button("실행 취소").disabled).toBe(false);
    expect(attachButton().disabled).toBe(false);
    expect(document.querySelector(".draw-empty")).toBeNull();
    key("z", mod);
    expect(attachButton().disabled).toBe(true);
    expect(button("다시 실행").disabled).toBe(false);
    key("z", { ...mod, shiftKey: true });
    expect(attachButton().disabled).toBe(false);
    act(() => button("실행 취소").click());
    act(() => button("다시 실행").click());
    act(() => button("전체 지우기").click());
    expect(attachButton().disabled).toBe(true);
    key("z", mod);
    expect(attachButton().disabled).toBe(false);
  });

  it("puts a pasted picture on the page, which takes its shape, and picks the select tool", async () => {
    mount(<DrawPad onCancel={vi.fn()} onAttach={vi.fn()} />);
    pictureSize = { w: 1000, h: 500 };
    await pasteImage();
    const pageEl = document.querySelector<HTMLElement>(".draw-page")!;
    expect(pageEl.style.getPropertyValue("--pw")).toBe("1000");
    expect(pageEl.style.getPropertyValue("--ph")).toBe("500");
    expect(tool("select").getAttribute("aria-pressed")).toBe("true");
    expect(attachButton().disabled).toBe(false);
    // Moved with the select tool, and the move is one undo step.
    stroke([300, 200], [350, 220]);
    key("z", mod);
    expect(attachButton().disabled).toBe(false);
    key("z", mod);
    expect(attachButton().disabled).toBe(true);
  });

  it("ignores a paste with no picture in it", async () => {
    mount(<DrawPad onCancel={vi.fn()} onAttach={vi.fn()} />);
    await pasteImage(new File(["hi"], "note.txt", { type: "text/plain" }));
    expect(attachButton().disabled).toBe(true);
  });

  it("attaches the page as a PNG", async () => {
    const onAttach = vi.fn();
    mount(<DrawPad onCancel={vi.fn()} onAttach={onAttach} />);
    stroke([10, 10], [100, 80]);
    await act(async () => attachButton().click());
    expect(onAttach).toHaveBeenCalledTimes(1);
    const file = onAttach.mock.calls[0][0] as File;
    expect(file.type).toBe("image/png");
    expect(file.name).toMatch(/^drawing-\d{8}-\d{6}\.png$/);
  });

  it("closes at once when nothing is drawn, and asks before throwing a drawing away", () => {
    const onCancel = vi.fn();
    mount(<DrawPad onCancel={onCancel} onAttach={vi.fn()} />);
    key("Escape");
    expect(onCancel).toHaveBeenCalledTimes(1);
    onCancel.mockClear();
    stroke([10, 10], [100, 80]);
    key("Escape");
    expect(onCancel).not.toHaveBeenCalled();
    const ask = document.querySelector(".draw-ask")!;
    expect(ask.textContent).toContain("그린 걸 버릴까요?");
    act(() => [...ask.querySelectorAll("button")].find((b) => b.textContent === "계속 그리기")!.click());
    expect(document.querySelector(".draw-ask")).toBeNull();
    act(() => [...document.querySelectorAll<HTMLButtonElement>(".draw-foot button")].find((b) => b.textContent === "취소")!.click());
    act(() => [...document.querySelectorAll<HTMLButtonElement>(".draw-ask button")].find((b) => b.textContent === "버리기")!.click());
    expect(onCancel).toHaveBeenCalledTimes(1);
  });
});

describe("the composer's 그리기", () => {
  const bots = [{ id: "a", name: "개발자", status: "idle", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo];

  it("opens the pad from the + menu, and 첨부 puts the drawing in the composer as a picture", async () => {
    mount(<Composer agents={bots} selected="a" selectedKind="agent" placeholder="메시지" onSend={vi.fn(async () => true)} />);
    act(() => document.querySelector<HTMLButtonElement>(".attach-btn")!.click());
    const item = [...document.querySelectorAll<HTMLButtonElement>(".plus-menu [role=menuitem]")].find((b) => b.textContent === "그리기")!;
    expect(item).toBeTruthy();
    act(() => item.click());
    expect(document.querySelector(".draw-sheet")).not.toBeNull();
    stroke([10, 10], [100, 80]);
    await act(async () => attachButton().click());
    for (let i = 0; i < 50 && !document.querySelector(".attach-remove"); i++) {
      await act(async () => {
        await new Promise((r) => setTimeout(r, 5));
      });
    }
    expect(document.querySelector(".draw-sheet")).toBeNull();
    expect(saveUpload).toHaveBeenCalledTimes(1);
    expect(saveUpload.mock.calls[0][0]).toMatch(/^drawing-.*\.png$/);
    expect(document.querySelector(".attach-remove")).not.toBeNull();
  });
});
