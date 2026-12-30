/**
 * @vitest-environment happy-dom
 */
import { act, useState, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "../api";
import { translate } from "../i18n";
import { previewMark, previewSubject, setPreviewMark, setPreviewSlot, setPreviewSubject } from "../previewNote";
import { regionNote } from "../pictureRegions";
import { withReply } from "../reply";
import type { AgentInfo } from "../types";
import { attachMarkdown, Composer } from "./Composer";
import { MediaPreview } from "./MediaPreview";

vi.mock("../clipboard", () => ({
  writeClipboardImage: vi.fn(async () => {}),
  canWriteClipboardImage: () => true,
}));
vi.mock("../transport", async (real) => ({
  ...(await real<typeof import("../transport")>()),
  fileSrc: (path: string) => `asset://localhost${path}`,
}));
vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const PATH = "/Users/me/a.png";
const NOTE = "1번은 제목";
const bots = [{ id: "a", name: "개발자", status: "idle", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo];

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function mount(node: ReactNode) {
  host = document.createElement("div");
  host.id = "root";
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

function rect(width: number, height: number): DOMRect {
  return {
    x: 0,
    y: 0,
    top: 0,
    left: 0,
    right: width,
    bottom: height,
    width,
    height,
    toJSON() {
      return {};
    },
  } as DOMRect;
}

function bar(top: number, bottom: number): DOMRect {
  return { ...rect(800, bottom - top), y: top, top, bottom } as DOMRect;
}

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  setPreviewSubject(null);
  setPreviewMark(null);
  setPreviewSlot(false);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function shot(path = PATH) {
  return { src: "/a.png", alt: "a.png", kind: "image" as const, path };
}

/** A composer tall enough that an open picture would lift it. */
function withBar(node: ReactNode) {
  host = document.createElement("div");
  host.id = "root";
  const split = document.createElement("div");
  split.className = "chat-split";
  const composer = document.createElement("form");
  composer.className = "composer";
  split.appendChild(composer);
  const mountPoint = document.createElement("div");
  host.append(split, mountPoint);
  document.body.appendChild(host);
  vi.spyOn(composer, "getBoundingClientRect").mockReturnValue(bar(700, 800));
  root = createRoot(mountPoint);
  act(() => root?.render(node));
}

async function loadPicture() {
  const img = document.querySelector<HTMLImageElement>(".img-preview-frame img");
  if (!img) throw new Error("no picture");
  Object.defineProperty(img, "naturalWidth", { configurable: true, value: 400 });
  Object.defineProperty(img, "naturalHeight", { configurable: true, value: 200 });
  img.getBoundingClientRect = () => rect(200, 100);
  await act(async () => {
    img.dispatchEvent(new Event("load"));
  });
  return img;
}

function pointer(el: Element, type: string, x: number, y: number) {
  act(() => {
    el.dispatchEvent(
      new PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, pointerId: 1, button: 0 }),
    );
  });
}

function drag(from: [number, number], to: [number, number]) {
  const frame = document.querySelector(".img-preview-frame");
  if (!frame) throw new Error("no frame");
  pointer(frame, "pointerdown", from[0], from[1]);
  pointer(frame, "pointermove", to[0], to[1]);
  pointer(frame, "pointerup", to[0], to[1]);
}

/**
 * A browser runs the pointerup handlers, then microtasks, and only then sends
 * click as its own task. The click has to be late or the test hides the bug.
 */
async function dragOn(el: Element, from: [number, number], to: [number, number]) {
  pointer(el, "pointerdown", from[0], from[1]);
  pointer(el, "pointermove", to[0], to[1]);
  pointer(el, "pointerup", to[0], to[1]);
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
  act(() => {
    el.dispatchEvent(new MouseEvent("click", { bubbles: true }));
  });
}

function labels() {
  return [...document.querySelectorAll(".img-region button")].map((b) => b.textContent);
}

/** The file's own bytes, not the preview `<img>`, which another origin would taint. */
function pictureBytes() {
  const bitmap = { width: 400, height: 200, close: vi.fn() };
  vi.stubGlobal(
    "fetch",
    vi.fn(async () => ({ ok: true, status: 200, blob: async () => new Blob(["png"]) })),
  );
  vi.stubGlobal("createImageBitmap", vi.fn(async () => bitmap));
  return bitmap;
}

function canvasStub(onDraw?: (src: unknown) => void) {
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({
    drawImage(src: unknown) {
      onDraw?.(src);
    },
    strokeRect() {},
    beginPath() {},
    arc() {},
    fill() {},
    fillText() {},
    lineWidth: 0,
    strokeStyle: "",
    fillStyle: "",
    font: "",
    textAlign: "left",
    textBaseline: "alphabetic",
    lineJoin: "miter",
  } as unknown as CanvasRenderingContext2D);
  vi.spyOn(HTMLCanvasElement.prototype, "toDataURL").mockReturnValue("data:image/png;base64,a");
}

describe("regions on a picture", () => {
  it("numbers each drag, and renumbers when a number is removed", async () => {
    mount(<MediaPreview shots={[shot()]} start={0} onClose={() => {}} />);
    await loadPicture();
    const select = document.querySelector<HTMLButtonElement>("[aria-label='영역 선택']");
    expect(select?.getAttribute("aria-pressed")).toBe("false");
    act(() => select?.click());
    expect(select?.getAttribute("aria-pressed")).toBe("true");
    expect(document.querySelector(".img-preview")?.classList.contains("is-selecting")).toBe(true);
    drag([10, 10], [110, 60]);
    expect(labels()).toEqual(["1"]);
    drag([20, 20], [80, 70]);
    expect(labels()).toEqual(["1", "2"]);
    const first = document.querySelector<HTMLButtonElement>("[aria-label='1번 영역 고치기']");
    act(() => first?.click());
    expect(labels()).toEqual(["1", "2"]);
    act(() => document.querySelector<HTMLButtonElement>("[aria-label='영역 지우기']")?.click());
    expect(labels()).toEqual(["1"]);
    expect(document.querySelector("[aria-label='2번 영역 고치기']")).toBeNull();
  });

  it("opens a note beside a new box, folds it on Enter, and drops an empty one on Escape", async () => {
    mount(<MediaPreview shots={[shot()]} start={0} onClose={() => {}} />);
    await loadPicture();
    act(() => document.querySelector<HTMLButtonElement>("[aria-label='영역 선택']")?.click());
    expect(document.querySelectorAll(".img-preview-bar button.is-region.is-on")).toHaveLength(1);
    drag([10, 10], [110, 60]);
    expect(document.querySelectorAll(".img-region.is-now")).toHaveLength(1);
    const area = document.querySelector<HTMLTextAreaElement>(".img-region-pop textarea");
    expect(area?.getAttribute("placeholder")).toBe("이 부분에 대해 적어 주세요.");
    const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set;
    act(() => {
      set?.call(area, "버튼이 작아요.");
      area?.dispatchEvent(new Event("input", { bubbles: true }));
    });
    act(() => area?.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true })));
    expect(document.querySelector(".img-region-pop")).toBeNull();
    expect(labels()).toEqual(["1"]);
    expect(previewMark()?.regions[0]?.text).toBe("버튼이 작아요.");
    // A second box, still empty, goes away with Escape. The first note stays.
    drag([20, 20], [80, 70]);
    expect(labels()).toEqual(["1", "2"]);
    expect(document.querySelectorAll(".img-region.is-now")).toHaveLength(1);
    act(() => window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true })));
    expect(labels()).toEqual(["1"]);
    expect(document.querySelector(".img-region-pop")).toBeNull();
    expect(previewMark()?.regions.map((r) => r.text)).toEqual(["버튼이 작아요."]);
  });

  it("draws a new box inside one, and a press that does not move edits it", async () => {
    mount(<MediaPreview shots={[shot()]} start={0} onClose={() => {}} />);
    await loadPicture();
    act(() => document.querySelector<HTMLButtonElement>("[aria-label='영역 선택']")?.click());
    drag([10, 10], [110, 60]);
    const area = document.querySelector<HTMLTextAreaElement>(".img-region-pop textarea");
    const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set;
    act(() => {
      set?.call(area, "버튼이 작아요.");
      area?.dispatchEvent(new Event("input", { bubbles: true }));
    });
    const region = document.querySelector(".img-region");
    if (!region) throw new Error("no region");
    await dragOn(region, [30, 30], [70, 50]);
    expect(labels()).toEqual(["1", "2"]);
    expect(document.querySelector(".img-region.is-now button")?.textContent).toBe("2");
    expect(document.querySelector<HTMLTextAreaElement>(".img-region-pop textarea")?.value).toBe("");
    expect(previewMark()?.regions[0]?.text).toBe("버튼이 작아요.");
    // A press on the number does not start a box.
    const number = document.querySelector<HTMLButtonElement>("[aria-label='1번 영역 고치기']");
    if (!number) throw new Error("no number");
    pointer(number, "pointerdown", 100, 8);
    pointer(number, "pointermove", 140, 40);
    pointer(number, "pointerup", 140, 40);
    expect(labels()).toEqual(["1", "2"]);
    act(() => number.click());
    expect(document.querySelector(".img-region.is-now button")?.textContent).toBe("1");
    expect(document.querySelector<HTMLTextAreaElement>(".img-region-pop textarea")?.value).toBe("버튼이 작아요.");
    // A press that stays put opens that box and does not add one.
    act(() => document.querySelector<HTMLButtonElement>("[aria-label='완료']")?.click());
    expect(document.querySelector(".img-region-pop")).toBeNull();
    const second = [...document.querySelectorAll(".img-region")].find((el) => el.querySelector("button")?.textContent === "2");
    if (!second) throw new Error("no second region");
    act(() => {
      second.dispatchEvent(
        new PointerEvent("pointerdown", { bubbles: true, cancelable: true, clientX: 40, clientY: 36, pointerId: 1, button: 0 }),
      );
      second.dispatchEvent(
        new PointerEvent("pointerup", { bubbles: true, cancelable: true, clientX: 40, clientY: 36, pointerId: 1, button: 0 }),
      );
    });
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    act(() => second.dispatchEvent(new MouseEvent("click", { bubbles: true })));
    expect(labels()).toEqual(["1", "2"]);
    expect(document.querySelector(".img-region.is-now button")?.textContent).toBe("2");
  });

  it("focuses a note without moving the picture", async () => {
    mount(<MediaPreview shots={[shot()]} start={0} onClose={() => {}} />);
    await loadPicture();
    act(() => document.querySelector<HTMLButtonElement>("[aria-label='영역 선택']")?.click());
    const frame = document.querySelector<HTMLElement>(".img-preview-frame");
    const placed = frame?.getAttribute("style");
    const focus = vi.spyOn(HTMLTextAreaElement.prototype, "focus");
    drag([10, 10], [110, 60]);
    expect(frame?.getAttribute("style")).toBe(placed);
    expect(focus.mock.calls.some((args) => (args[0] as { preventScroll?: boolean } | undefined)?.preventScroll === true)).toBe(true);
    focus.mockClear();
    const area = document.querySelector<HTMLTextAreaElement>(".img-region-pop textarea");
    const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set;
    act(() => {
      set?.call(area, "그대로");
      area?.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(focus).not.toHaveBeenCalled();
    expect(frame?.getAttribute("style")).toBe(placed);
    act(() => document.querySelector<HTMLButtonElement>("[aria-label='완료']")?.click());
    expect(frame?.getAttribute("style")).toBe(placed);
  });

  it("keeps the picture still for the first box, and moves the note when the box moves", async () => {
    const seen: { cb: ResizeObserverCallback }[] = [];
    class Watch {
      cb: ResizeObserverCallback;
      constructor(cb: ResizeObserverCallback) {
        this.cb = cb;
        seen.push(this);
      }
      observe() {}
      unobserve() {}
      disconnect() {
        const at = seen.indexOf(this);
        if (at >= 0) seen.splice(at, 1);
      }
    }
    vi.stubGlobal("ResizeObserver", Watch);
    function Chat() {
      return (
        <>
          <Composer agents={bots} selected="a" selectedKind="agent" placeholder="메시지" onSend={async () => true} />
          <MediaPreview shots={[shot()]} start={0} onClose={() => {}} />
        </>
      );
    }
    mount(<Chat />);
    await loadPicture();
    // The picture's place follows this row. Select holds it before a box exists,
    // so the first box does not move the picture.
    const heldTop = () => (document.querySelector(".composer-region, .composer-region-slot") ? 80 : 40);
    expect(heldTop()).toBe(40);
    act(() => document.querySelector<HTMLButtonElement>("[aria-label='영역 선택']")?.click());
    const before = heldTop();
    expect(before).toBe(80);
    drag([10, 10], [110, 60]);
    expect(document.querySelector(".composer-region-slot")).toBeNull();
    expect(heldTop()).toBe(before);
    const cell = document.querySelector(".img-preview-cell");
    const region = document.querySelector(".img-region");
    if (!cell || !region) throw new Error("no box");
    cell.getBoundingClientRect = () => rect(900, 700);
    const boxAt = (left: number, top: number) => {
      region.getBoundingClientRect = () =>
        ({ ...rect(80, 60), x: left, y: top, left, top, right: left + 80, bottom: top + 60 }) as DOMRect;
    };
    const follow = () => {
      for (const watch of [...seen]) watch.cb([], watch as unknown as ResizeObserver);
    };
    boxAt(120, 90);
    act(follow);
    const pop = document.querySelector<HTMLElement>(".img-region-pop");
    expect(pop?.style.left).toBe("214px");
    expect(pop?.style.top).toBe("90px");
    boxAt(300, 220);
    act(follow);
    expect(pop?.style.left).toBe("394px");
    expect(pop?.style.top).toBe("220px");
  });

  it("shows a region chip above the composer and hides it when the last box goes", async () => {
    function Chat() {
      return (
        <>
          <Composer
            agents={bots}
            selected="a"
            selectedKind="agent"
            placeholder="메시지"
            onSend={async () => true}
          />
          <MediaPreview shots={[shot()]} start={0} onClose={() => {}} />
        </>
      );
    }
    mount(<Chat />);
    await loadPicture();
    expect(document.querySelector(".composer-region")).toBeNull();
    expect(document.querySelector(".composer-region-slot")).toBeNull();
    act(() => document.querySelector<HTMLButtonElement>("[aria-label='영역 선택']")?.click());
    expect(document.querySelector(".composer-region")).toBeNull();
    expect(document.querySelector(".composer-region-slot")).not.toBeNull();
    drag([10, 10], [110, 60]);
    const chip = document.querySelector(".composer-region");
    expect(chip?.textContent).toBe("영역 1개");
    expect(chip?.querySelector("img")?.getAttribute("src")).toBe("/a.png");
    expect(chip?.querySelector("button")).toBeNull();
    drag([120, 20], [160, 50]);
    expect(document.querySelector(".composer-region")?.textContent).toBe("영역 2개");
    act(() => document.querySelector<HTMLButtonElement>("[aria-label='영역 지우기']")?.click());
    expect(document.querySelector(".composer-region")?.textContent).toBe("영역 1개");
    act(() => document.querySelector<HTMLButtonElement>("[aria-label='1번 영역 고치기']")?.click());
    act(() => document.querySelector<HTMLButtonElement>("[aria-label='영역 지우기']")?.click());
    expect(document.querySelector(".composer-region")).toBeNull();
    expect(document.querySelector(".composer-region-slot")).not.toBeNull();
  });

  it("sends the boxes and a marked copy with the note, and the same note when there are no boxes", async () => {
    const save = vi.spyOn(api, "saveUpload").mockResolvedValue("/tmp/uploads/marked.png");
    const drawn: unknown[] = [];
    const bitmap = pictureBytes();
    canvasStub((src) => drawn.push(src));
    const sent: string[] = [];
    function Chat() {
      const [open, setOpen] = useState(true);
      return (
        <>
          <Composer
            agents={bots}
            selected="a"
            selectedKind="agent"
            placeholder="메시지"
            onSend={async (raw) => {
              sent.push(raw);
              return true;
            }}
          />
          {open ? (
            <MediaPreview shots={[shot()]} start={0} onClose={() => setOpen(false)} />
          ) : null}
        </>
      );
    }
    mount(<Chat />);
    await loadPicture();
    act(() => document.querySelector<HTMLButtonElement>("[aria-label='영역 선택']")?.click());
    drag([10, 10], [110, 60]);
    const box = document.querySelector<HTMLElement>(".composer-input")!;
    act(() => {
      box.textContent = NOTE;
      box.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => {
      document.querySelector<HTMLButtonElement>("button[type='submit']")!.click();
    });
    const note = regionNote(400, 200, [{ x: 20, y: 20, w: 200, h: 100 }], "/tmp/uploads/marked.png");
    const body = [NOTE, attachMarkdown({ name: "a.png", path: PATH, image: true })].join("\n\n");
    expect(sent).toEqual([withReply(body, [], { ref: PATH }, false, note)]);
    expect(sent[0]).toContain("marked: /tmp/uploads/marked.png");
    expect(sent[0]).toContain(`![a.png](${PATH})`);
    expect(sent[0]).not.toContain("](/tmp/uploads/marked.png)");
    expect(save).toHaveBeenCalled();
    expect(drawn[0]).toBe(bitmap);
    expect(drawn.some((src) => src instanceof HTMLImageElement)).toBe(false);
    expect(document.querySelector(".img-preview")).toBeNull();
    expect(previewMark()).toBeNull();

    sent.length = 0;
    save.mockClear();
    function Plain() {
      const [open, setOpen] = useState(true);
      return (
        <>
          <Composer
            agents={bots}
            selected="a"
            selectedKind="agent"
            placeholder="메시지"
            onSend={async (raw) => {
              sent.push(raw);
              return true;
            }}
          />
          {open ? <MediaPreview shots={[shot()]} start={0} onClose={() => setOpen(false)} /> : null}
        </>
      );
    }
    act(() => root?.render(<Plain />));
    const again = document.querySelector<HTMLElement>(".composer-input")!;
    act(() => {
      again.textContent = NOTE;
      again.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => {
      document.querySelector<HTMLButtonElement>("button[type='submit']")!.click();
    });
    expect(sent).toEqual([withReply(body, [], { ref: PATH }, false)]);
    expect(save).not.toHaveBeenCalled();
  });

  it("sends the areas when the whole-picture note is empty, and not a suggestion", async () => {
    vi.spyOn(api, "saveUpload").mockResolvedValue("/tmp/uploads/marked.png");
    pictureBytes();
    canvasStub();
    const sent: string[] = [];
    function Chat() {
      const [open, setOpen] = useState(true);
      return (
        <>
          <Composer
            agents={bots}
            selected="a"
            selectedKind="agent"
            placeholder="메시지"
            suggest={{ text: "머지해줘", reply: "m1" }}
            onSend={async (raw) => {
              sent.push(raw);
              return true;
            }}
          />
          {open ? <MediaPreview shots={[shot()]} start={0} onClose={() => setOpen(false)} /> : null}
        </>
      );
    }
    mount(<Chat />);
    await loadPicture();
    const box = document.querySelector<HTMLElement>(".composer-input")!;
    const send = () => document.querySelector<HTMLButtonElement>("button[type='submit']")!;
    expect(box.getAttribute("data-placeholder")).toBe('"a.png"에 대한 메시지');
    expect(send().disabled).toBe(true);
    act(() => document.querySelector<HTMLButtonElement>("[aria-label='영역 선택']")?.click());
    drag([10, 10], [110, 60]);
    expect(box.getAttribute("data-placeholder")).toBe("전체에 대해 할 말을 적어 주세요.");
    expect(send().disabled).toBe(false);
    await act(async () => {
      send().click();
    });
    const note = regionNote(400, 200, [{ x: 20, y: 20, w: 200, h: 100 }], "/tmp/uploads/marked.png");
    const picture = attachMarkdown({ name: "a.png", path: PATH, image: true });
    expect(sent).toEqual([withReply(picture, [], { ref: PATH }, false, note)]);
    expect(sent[0]).not.toContain("머지해줘");
  });

  it("leaves the picture up when the marked copy cannot be saved", async () => {
    vi.spyOn(api, "saveUpload").mockRejectedValue(new Error("disk"));
    vi.spyOn(api, "noteUiError").mockResolvedValue();
    pictureBytes();
    canvasStub();
    const onSend = vi.fn(async () => true);
    function Chat() {
      return (
        <>
          <Composer agents={bots} selected="a" selectedKind="agent" placeholder="메시지" onSend={onSend} />
          <MediaPreview shots={[shot()]} start={0} onClose={() => {}} />
        </>
      );
    }
    mount(<Chat />);
    await loadPicture();
    act(() => document.querySelector<HTMLButtonElement>("[aria-label='영역 선택']")?.click());
    drag([10, 10], [110, 60]);
    const box = document.querySelector<HTMLElement>(".composer-input")!;
    act(() => {
      box.textContent = NOTE;
      box.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => {
      document.querySelector<HTMLButtonElement>("button[type='submit']")!.click();
    });
    expect(onSend).not.toHaveBeenCalled();
    expect(document.querySelector(".img-preview")).not.toBeNull();
    expect(labels()).toEqual(["1"]);
    expect(box.textContent).toContain(NOTE);
    expect(api.noteUiError).toHaveBeenCalledWith("picture region: disk");
  });

  it("leaves the note when the picture file cannot be read", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => ({ ok: false, status: 404, blob: async () => new Blob() })));
    const note = vi.spyOn(api, "noteUiError").mockResolvedValue();
    const onSend = vi.fn(async () => true);
    mount(
      <>
        <Composer agents={bots} selected="a" selectedKind="agent" placeholder="메시지" onSend={onSend} />
        <MediaPreview shots={[shot()]} start={0} onClose={() => {}} />
      </>,
    );
    await loadPicture();
    act(() => document.querySelector<HTMLButtonElement>("[aria-label='영역 선택']")?.click());
    drag([10, 10], [110, 60]);
    const box = document.querySelector<HTMLElement>(".composer-input")!;
    act(() => {
      box.textContent = NOTE;
      box.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => {
      document.querySelector<HTMLButtonElement>("button[type='submit']")!.click();
    });
    expect(onSend).not.toHaveBeenCalled();
    expect(box.textContent).toContain(NOTE);
    expect(note).toHaveBeenCalledWith("picture region: 404");
  });

  it("sends the words typed beside a box inside the note", async () => {
    vi.spyOn(api, "saveUpload").mockResolvedValue("/tmp/uploads/marked.png");
    pictureBytes();
    canvasStub();
    const sent: string[] = [];
    mount(
      <>
        <Composer
          agents={bots}
          selected="a"
          selectedKind="agent"
          placeholder="메시지"
          onSend={async (raw) => {
            sent.push(raw);
            return true;
          }}
        />
        <MediaPreview shots={[shot()]} start={0} onClose={() => {}} />
      </>,
    );
    await loadPicture();
    act(() => document.querySelector<HTMLButtonElement>("[aria-label='영역 선택']")?.click());
    drag([10, 10], [110, 60]);
    const area = document.querySelector<HTMLTextAreaElement>(".img-region-pop textarea");
    const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set;
    act(() => {
      set?.call(area, "버튼이 작아요.");
      area?.dispatchEvent(new Event("input", { bubbles: true }));
    });
    const box = document.querySelector<HTMLElement>(".composer-input")!;
    act(() => {
      box.textContent = NOTE;
      box.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => {
      document.querySelector<HTMLButtonElement>("button[type='submit']")!.click();
    });
    const note = regionNote(400, 200, [{ x: 20, y: 20, w: 200, h: 100, text: "버튼이 작아요." }], "/tmp/uploads/marked.png");
    const body = [NOTE, attachMarkdown({ name: "a.png", path: PATH, image: true })].join("\n\n");
    expect(sent).toEqual([withReply(body, [], { ref: PATH }, false, note)]);
  });
});

describe("whose picture it is", () => {
  it("hides the reply bar and Select for an unsent attachment", () => {
    withBar(<MediaPreview shots={[shot()]} start={0} onClose={() => {}} reply={false} />);
    const preview = document.querySelector(".img-preview") as HTMLElement;
    expect(preview.classList.contains("has-composer")).toBe(false);
    expect(preview.classList.contains("no-reply")).toBe(true);
    expect(preview.style.getPropertyValue("--preview-composer")).toBe("");
    expect(document.querySelector("[aria-label='영역 선택']")).toBeNull();
    expect(previewSubject()).toBeNull();
  });

  it("keeps the reply bar and Select for a picture a bot sent", () => {
    withBar(<MediaPreview shots={[shot()]} start={0} onClose={() => {}} />);
    const preview = document.querySelector(".img-preview") as HTMLElement;
    expect(preview.classList.contains("has-composer")).toBe(true);
    expect(preview.classList.contains("no-reply")).toBe(false);
    expect(preview.style.getPropertyValue("--preview-composer")).toBe("100px");
    expect(document.querySelector("[aria-label='영역 선택']")).not.toBeNull();
    expect(previewSubject()?.ref).toBe(PATH);
  });
});
