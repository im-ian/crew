/**
 * @vitest-environment happy-dom
 */
import { act, createRef } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../api";
import { translate } from "../i18n";
import { splitReplies, type ReplyTarget } from "../reply";
import type { AgentInfo } from "../types";
import { AttachPhotos } from "./AttachPhotos";
import { Composer, type ComposerHandle } from "./Composer";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});
vi.mock("../clipboard", () => ({ writeClipboardImage: vi.fn(), canWriteClipboardImage: () => false }));
vi.mock("../transport", async (real) => ({
  ...(await real<typeof import("../transport")>()),
  fileSrc: (path: string) => `asset://localhost${path}`,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const bots = ["a", "b"].map((id) => ({ id, name: id, status: "idle", cmd: [], cwd: "", routines: [] }) as unknown as AgentInfo);
const sent: string[] = [];
const edited: string[] = [];
let takes = true;
let root: Root;
let handle = createRef<ComposerHandle>();
const size = { left: 0, top: 0, right: 200, bottom: 100, width: 200, height: 100, x: 0, y: 0, toJSON: () => ({}) } as DOMRect;

function show(selected: string) {
  act(() =>
    root.render(
      <Composer
        ref={handle}
        agents={bots}
        selected={selected}
        selectedKind="agent"
        placeholder="메시지"
        onSend={async (raw) => {
          sent.push(raw);
          return takes;
        }}
        onEdit={async (_id, raw) => {
          edited.push(raw);
          return "saved";
        }}
      />,
    ),
  );
}

beforeEach(() => {
  vi.stubGlobal("requestAnimationFrame", (fn: FrameRequestCallback) => {
    fn(0);
    return 0;
  });
  vi.stubGlobal("fetch", vi.fn(async () => ({ ok: true, status: 200, blob: async () => new Blob(["png"]) })));
  vi.stubGlobal("createImageBitmap", vi.fn(async () => ({ width: 400, height: 200, close() {} })));
  const ctx = new Proxy({}, { get: () => () => {}, set: () => true });
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(ctx as never);
  vi.spyOn(HTMLCanvasElement.prototype, "toDataURL").mockReturnValue("data:image/png;base64,AA==");
  vi.spyOn(HTMLImageElement.prototype, "naturalWidth", "get").mockReturnValue(400);
  vi.spyOn(HTMLImageElement.prototype, "naturalHeight", "get").mockReturnValue(200);
  vi.spyOn(HTMLImageElement.prototype, "getBoundingClientRect").mockReturnValue(size);
  window.matchMedia = ((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} })) as never;
  let n = 0;
  vi.spyOn(api, "saveUpload").mockImplementation(async () => `/up/regions-${++n}.png`);
  vi.spyOn(api, "noteUiError").mockResolvedValue(undefined as never);
  vi.spyOn(api, "pathKinds").mockImplementation(async (paths) => paths.map(() => "file" as const));
  const host = document.createElement("div");
  host.id = "root";
  document.body.appendChild(host);
  root = createRoot(host);
  handle = createRef<ComposerHandle>();
  sent.length = 0;
  edited.length = 0;
  takes = true;
  show("a");
});

afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const attach = (...paths: string[]) => act(async () => handle.current!.attachPaths(paths));
const click = (selector: string, i = 0) => act(() => document.querySelectorAll<HTMLElement>(selector)[i].click());
const select = () => document.querySelector<HTMLButtonElement>(".img-preview [aria-label='영역 선택']");
const boxes = () => document.querySelectorAll(".img-preview .img-region").length;
const badges = () => [...document.querySelectorAll(".attach-regions")].map((el) => el.textContent);
const close = () => click(".img-preview-close");
function draw(from: [number, number], to: [number, number]) {
  const frame = document.querySelector(".img-preview-frame")!;
  for (const [type, [x, y]] of [["pointerdown", from], ["pointermove", to], ["pointerup", to]] as const)
    act(() => void frame.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, pointerId: 1, button: 0 })));
}
/** Draws one box on the i-th attached picture, in a preview of its own. */
function mark(i: number) {
  click(".attach-photo-frame", i);
  act(() => select()!.click());
  draw([10, 10], [60, 40]);
  close();
}
function type(text: string) {
  const box = document.querySelector<HTMLElement>(".composer-input")!;
  act(() => {
    box.textContent = text;
    box.dispatchEvent(new Event("input", { bubbles: true }));
  });
}
const send = () => act(async () => document.querySelector<HTMLButtonElement>("button[type='submit']")!.click());
const quote = (n: number): ReplyTarget => ({ id: `${n}`, from: "b", who: "비", text: `말 ${n}` });

describe("boxes on a picture that is not sent yet", () => {
  it("stay with the picture when the preview closes, and can be taken off", async () => {
    await attach("/p/a.png");
    mark(0);
    expect(badges()).toEqual(["영역 1개"]);
    click(".attach-photo-frame");
    expect(document.querySelector(".img-preview.no-reply")).not.toBeNull();
    expect(boxes()).toBe(1);
    click(".img-region-n");
    click("[aria-label='영역 지우기']");
    expect(boxes()).toBe(0);
    close();
    expect(badges()).toEqual([]);
    type("그냥");
    await send();
    expect(sent).toEqual(["그냥\n\n![a.png](/p/a.png)"]);
    expect(api.saveUpload).not.toHaveBeenCalled();
  });

  it("are each picture's own, with nothing to drop on the way to the next", async () => {
    await attach("/p/a.png", "/p/b.png");
    mark(0);
    click(".attach-photo-frame");
    click(".img-preview-edge.is-next");
    expect(document.querySelector(".img-preview-ask")).toBeNull();
    expect(boxes()).toBe(0);
    act(() => select()!.click());
    draw([20, 20], [80, 60]);
    draw([90, 20], [120, 60]);
    act(() => document.querySelector<HTMLButtonElement>(".img-preview .is-region")!.click());
    click(".img-preview-edge.is-prev");
    expect(boxes()).toBe(1);
    close();
    expect(badges()).toEqual(["영역 1개", "영역 2개"]);
  });

  it("go as a quote of their own picture, past five picked ones", async () => {
    await attach("/p/a.png", "/p/b.png", "/p/c.png");
    mark(0);
    mark(2);
    act(() => {
      for (let n = 1; n <= 5; n++) handle.current!.replyTo(quote(n));
    });
    type("여기 고쳐 줘");
    await send();
    expect(sent).toHaveLength(1);
    const { replies, body } = splitReplies(sent[0]);
    expect(replies.slice(0, 5).map((r) => r.snippet)).toEqual(["말 1", "말 2", "말 3", "말 4", "말 5"]);
    expect(replies.slice(5).map((r) => [r.from, r.snippet, r.regions?.raw])).toEqual([
      ["picture", "/p/a.png", "image 400x200\n1: x=20 y=20 w=100 h=60\nmarked: /up/regions-1.png"],
      ["picture", "/p/c.png", "image 400x200\n1: x=20 y=20 w=100 h=60\nmarked: /up/regions-2.png"],
    ]);
    expect(body).toBe("여기 고쳐 줘\n\n![a.png](/p/a.png)\n![b.png](/p/b.png)\n![c.png](/p/c.png)");
    expect(document.querySelector(".chip-row")).toBeNull();
  });

  it("keep the words, the file and the boxes when the copy cannot be saved", async () => {
    await attach("/p/a.png");
    mark(0);
    type("여기");
    vi.mocked(api.saveUpload).mockRejectedValueOnce(new Error("disk"));
    await send();
    expect(sent).toEqual([]);
    expect(document.querySelector(".composer-input")!.textContent).toBe("여기");
    expect(badges()).toEqual(["영역 1개"]);
    expect(document.querySelector(".attach-error")?.textContent).toContain("보내지 않았어요.");
    expect(api.noteUiError).toHaveBeenCalledWith("picture region: disk");
    await send();
    expect(sent).toHaveLength(1);
    expect(document.querySelector(".attach-error")).toBeNull();
  });

  it("come back with a refused send, and the copy is not saved twice", async () => {
    await attach("/p/a.png");
    mark(0);
    takes = false;
    await send();
    expect(badges()).toEqual(["영역 1개"]);
    takes = true;
    await send();
    expect(sent[1]).toBe(sent[0]);
    expect(api.saveUpload).toHaveBeenCalledTimes(1);
  });

  it("wait in their chat's draft, and a send does not follow into another chat", async () => {
    await attach("/p/a.png");
    mark(0);
    let done = (_: string) => {};
    vi.mocked(api.saveUpload).mockImplementationOnce(() => new Promise((ok) => (done = ok)));
    await send();
    show("b");
    expect(badges()).toEqual([]);
    await act(async () => done("/up/late.png"));
    expect(sent).toEqual([]);
    show("a");
    expect(badges()).toEqual(["영역 1개"]);
    await send();
    expect(sent[0]).toContain("marked: /up/late.png");
  });

  it("go with an edited waiting line, and give back the draft's", async () => {
    await attach("/p/a.png");
    mark(0);
    await act(async () => handle.current!.edit("w1", "고칠 말", []));
    expect(badges()).toEqual([]);
    await attach("/p/new.png");
    mark(0);
    await send();
    expect(splitReplies(edited[0]).replies.map((r) => [r.snippet, r.regions?.count])).toEqual([["/p/new.png", 1]]);
    expect(badges()).toEqual(["영역 1개"]);
  });

  it("are not offered on a clip, or where nothing keeps them", async () => {
    await attach("/p/a.mp4");
    click(".attach-photo-frame");
    expect(document.querySelector(".img-preview video")).not.toBeNull();
    expect(select()).toBeNull();
    close();
    // A question card's answer has no place for them.
    act(() => root.render(<AttachPhotos photos={[{ id: "1", name: "a.png", path: "/p/a.png", preview: "/a.png" }]} onRemove={() => {}} />));
    click(".attach-photo-frame");
    expect(document.querySelector(".img-preview img")).not.toBeNull();
    expect(select()).toBeNull();
  });
});
