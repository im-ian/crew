/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { blank, bounds, commit, itemAt, moveItem, placePicture, redo, resizeTo, undo, type Item, type Text } from "../drawModel";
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

function type(value: string) {
  const box = document.querySelector<HTMLTextAreaElement>(".draw-text-edit")!;
  const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!;
  act(() => {
    set.call(box, value);
    box.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

function boxKey(k: string, more: KeyboardEventInit = {}) {
  const box = document.querySelector<HTMLTextAreaElement>(".draw-text-edit")!;
  act(() => {
    box.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...more }));
  });
}

function pointer(type: string, x: number, y: number, id = 1) {
  const ev = new MouseEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, button: 0 });
  Object.assign(ev, { pointerId: id, pointerType: id === 1 ? "mouse" : "touch" });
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
  const dot: Item = { kind: "stroke", id: "dot", tool: "pen", color: "#000", width: 2, points: [1, 1] };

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

describe("picking and moving items", () => {
  const pen: Item = { kind: "stroke", id: "s", tool: "pen", color: "#000", width: 4, points: [100, 100, 200, 100, 200, 200] };
  const rub: Item = { kind: "stroke", id: "e", tool: "eraser", color: "#000", width: 28, points: [150, 100, 150, 110] };
  const arrow: Item = { kind: "arrow", id: "a", color: "#000", width: 4, x1: 400, y1: 400, x2: 500, y2: 500 };
  const words: Text = { kind: "text", id: "t", text: "hi", color: "#000", size: 32, x: 600, y: 50, w: 40, h: 40 };

  it("finds an item by its line, not the empty space its corners span, and passes over eraser marks", () => {
    expect(itemAt([pen], 150, 103)?.id).toBe("s");
    expect(itemAt([pen], 150, 150)).toBeNull();
    expect(itemAt([pen, rub], 150, 104)?.id).toBe("s");
    expect(itemAt([arrow], 450, 452)?.id).toBe("a");
    expect(itemAt([arrow], 450, 480)).toBeNull();
    expect(itemAt([words], 620, 70)?.id).toBe("t");
    expect(itemAt([pen, arrow], 1000, 1000)).toBeNull();
  });

  it("moves a stroke, a shape and words alike, and keeps the box of each", () => {
    expect(moveItem(pen, 10, 20)).toMatchObject({ points: [110, 120, 210, 120, 210, 220] });
    expect(moveItem(arrow, -5, 5)).toMatchObject({ x1: 395, y1: 405, x2: 495, y2: 505 });
    expect(moveItem(words, 1, 2)).toMatchObject({ x: 601, y: 52 });
    expect(bounds(pen)).toEqual({ x: 98, y: 98, w: 104, h: 104 });
  });

  it("makes words larger by their corner, keeping their shape", () => {
    const big = resizeTo(words, 80) as Text;
    expect(big.size).toBe(64);
    expect(big.w).toBeGreaterThan(words.w);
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

  it("switches tools by the key's place on a Korean layout, where the letter is Hangul", () => {
    mount(<DrawPad onCancel={vi.fn()} onAttach={vi.fn()} />);
    key("ㄱ", { code: "KeyR" });
    expect(tool("rect").getAttribute("aria-pressed")).toBe("true");
    key("ㅁ", { code: "KeyA" });
    expect(tool("arrow").getAttribute("aria-pressed")).toBe("true");
  });

  it("keeps the stroke being drawn when a second finger lands and lifts", () => {
    mount(<DrawPad onCancel={vi.fn()} onAttach={vi.fn()} />);
    pointer("pointerdown", 10, 10);
    pointer("pointermove", 50, 40);
    pointer("pointerdown", 200, 200, 2);
    pointer("pointermove", 210, 210, 2);
    pointer("pointerup", 210, 210, 2);
    pointer("pointermove", 90, 70);
    pointer("pointerup", 90, 70);
    expect(attachButton().disabled).toBe(false);
    act(() => button("실행 취소").click());
    // One stroke, not two: a single step takes the page back to empty.
    expect(attachButton().disabled).toBe(true);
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

  it("types words where the page is clicked, and Enter puts them on the page", () => {
    mount(<DrawPad onCancel={() => {}} onAttach={() => {}} />);
    key("t");
    expect(tool("text").getAttribute("aria-pressed")).toBe("true");
    expect(tool("text").title).toBe("텍스트 (T)");
    pointer("pointerdown", 300, 200);
    const box = document.querySelector<HTMLTextAreaElement>(".draw-text-edit")!;
    expect(box).not.toBeNull();
    expect(document.activeElement).toBe(box);
    // Letters go to the box, not to the tool keys.
    key("p");
    expect(tool("text").getAttribute("aria-pressed")).toBe("true");
    type("안녕");
    boxKey("Enter");
    expect(document.querySelector(".draw-text-edit")).toBeNull();
    expect(attachButton().disabled).toBe(false);
    act(() => button("실행 취소").click());
    expect(attachButton().disabled).toBe(true);
  });

  it("drops the words being typed on Escape and keeps the pad open", () => {
    mount(<DrawPad onCancel={() => {}} onAttach={() => {}} />);
    key("t");
    pointer("pointerdown", 300, 200);
    type("draft");
    boxKey("Escape");
    expect(document.querySelector(".draw-text-edit")).toBeNull();
    expect(document.querySelector(".draw-sheet")).not.toBeNull();
    expect(document.querySelector(".draw-discard")).toBeNull();
    expect(attachButton().disabled).toBe(true);
  });

  it("opens placed words again on a double-click with the select tool", () => {
    mount(<DrawPad onCancel={() => {}} onAttach={() => {}} />);
    key("t");
    pointer("pointerdown", 300, 200);
    type("memo");
    boxKey("Enter");
    key("v");
    act(() => {
      canvas().dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true, clientX: 305, clientY: 200 }));
    });
    expect(document.querySelector<HTMLTextAreaElement>(".draw-text-edit")?.value).toBe("memo");
  });

  it("moves a drawn line with the select tool as one step, and Delete takes it off", () => {
    mount(<DrawPad onCancel={() => {}} onAttach={() => {}} />);
    stroke([100, 100], [200, 100]);
    key("v");
    stroke([150, 100], [150, 200]);
    // The move is a step of its own: undoing it leaves the line.
    act(() => button("실행 취소").click());
    expect(attachButton().disabled).toBe(false);
    act(() => button("다시 실행").click());
    // Picked again where it went, and removed.
    pointer("pointerdown", 150, 200);
    pointer("pointerup", 150, 200);
    key("Delete");
    expect(attachButton().disabled).toBe(true);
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
    // The app's own confirm, with what closing does and that it can't be undone.
    const ask = document.querySelector(".modal.open .dialog.draw-discard")!;
    expect(ask.querySelector("h3")?.textContent).toBe("그림을 첨부하지 않고 닫을까요?");
    expect(ask.querySelector("p")?.textContent).toBe("닫으면 그린 내용이 사라지고 되돌릴 수 없어요.");
    const acts = [...ask.querySelectorAll<HTMLButtonElement>(".actions.spread button")];
    expect(acts.map((b) => [b.textContent, b.className])).toEqual([["계속 그리기", "ghost"], ["닫기", "danger"]]);
    expect(ask.querySelector(".dialog-close")).toBeNull();
    act(() => acts[0].click());
    expect(document.querySelector(".draw-discard")).toBeNull();
    // Escape keeps drawing too.
    key("Escape");
    expect(document.querySelector(".draw-discard")).not.toBeNull();
    key("Escape");
    expect(document.querySelector(".draw-discard")).toBeNull();
    expect(onCancel).not.toHaveBeenCalled();
    act(() => [...document.querySelectorAll<HTMLButtonElement>(".draw-foot button")].find((b) => b.textContent === "취소")!.click());
    act(() => [...document.querySelectorAll<HTMLButtonElement>(".draw-discard button")].find((b) => b.textContent === "닫기")!.click());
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
