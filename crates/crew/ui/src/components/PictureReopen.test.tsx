/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "../api";
import { translate } from "../i18n";
import { regionNote } from "../pictureRegions";
import type { PictureQuote } from "../sentMarks";
import { MediaPreview } from "./MediaPreview";
import { RegionNotes } from "./RegionNotes";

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

let root: Root | undefined;
let host: HTMLDivElement | undefined;
let phone = false;

function media() {
  window.matchMedia = ((q: string) => ({
    matches: phone && q.includes("max-width"),
    media: q,
    addEventListener() {},
    removeEventListener() {},
  })) as unknown as typeof window.matchMedia;
}

function mount(node: ReactNode) {
  media();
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

afterEach(() => {
  phone = false;
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  vi.restoreAllMocks();
});

function shot(path = "/tmp/a.png", src = "/a.png") {
  return { src, alt: "a.png", kind: "image" as const, path };
}

function quote(
  path: string,
  regions: { n?: number; x: number; y: number; w: number; h: number; text?: string }[],
  ts: number,
  id = `m${ts}`,
): PictureQuote {
  return {
    id,
    path,
    ts,
    note: regionNote(
      400,
      200,
      regions.map((region) => ({ ...region, text: region.text ?? "" })),
      "/tmp/marked.png",
    ),
  };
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

function hover(el: Element, type: "mouseover" | "mouseout") {
  act(() => {
    el.dispatchEvent(new MouseEvent(type, { bubbles: true }));
  });
}

const NOW = new Date(2026, 5, 2, 16, 12).getTime();

describe("reopening sent areas", () => {
  it("draws sent boxes in white and shows the note on hover until the pointer reaches it", async () => {
    vi.spyOn(Date, "now").mockReturnValue(NOW);
    const sent = quote("/tmp/a.png", [{ n: 2, x: 10, y: 10, w: 40, h: 30, text: "버튼이 작아요." }], NOW);
    mount(<MediaPreview shots={[shot()]} start={0} onClose={() => {}} sent={{ quotes: [sent] }} />);
    await loadPicture();
    const box = document.querySelector<HTMLElement>(".img-region.is-sent");
    expect(box).not.toBeNull();
    expect(box?.querySelector("button")?.textContent).toBe("2");
    expect(document.querySelector(".img-preview-bar button.is-region")?.className).toContain("is-on");
    hover(box!, "mouseover");
    const pop = document.querySelector(".img-region-pop.is-read");
    expect(pop?.textContent).toContain("버튼이 작아요.");
    expect(pop?.textContent).toContain("오늘");
    expect(pop?.textContent).toContain("보냈어요.");
    hover(box!, "mouseout");
    hover(pop!, "mouseover");
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 200));
    });
    expect(document.querySelector(".img-region-pop.is-read")).not.toBeNull();
  });

  it("shows each area's own note when two boxes share a number", async () => {
    const first = quote("/tmp/a.png", [{ n: 1, x: 10, y: 10, w: 30, h: 20, text: "첫째 글" }], 1, "m1");
    const second = quote("/tmp/a.png", [{ n: 1, x: 80, y: 40, w: 30, h: 20, text: "둘째 글" }], 2, "m2");
    mount(<MediaPreview shots={[shot()]} start={0} onClose={() => {}} sent={{ quotes: [first, second] }} />);
    await loadPicture();
    const boxes = [...document.querySelectorAll<HTMLElement>(".img-region.is-sent")];
    expect(boxes).toHaveLength(2);
    const left = boxes.find((el) => el.style.left.startsWith("2.5"));
    const right = boxes.find((el) => el.style.left.startsWith("20"));
    if (!left || !right) throw new Error("boxes");
    hover(left, "mouseover");
    expect(left.className).toContain("is-now");
    expect(right.className).not.toContain("is-now");
    expect(document.querySelector(".img-region-pop.is-read")?.textContent).toContain("첫째 글");
    hover(left, "mouseout");
    hover(right, "mouseover");
    expect(right.className).toContain("is-now");
    expect(document.querySelector(".img-region-pop.is-read")?.textContent).toContain("둘째 글");
  });

  it("opens the second message's area 1 from its own row", async () => {
    const note = (text: string) => regionNote(400, 200, [{ n: 1, x: 10, y: 10, w: 40, h: 30, text }], "/tmp/marked.png");
    api.pictureQuotes = vi.fn(async () => [
      { id: "m1", path: "/tmp/a.png", ts: 1, note: note("첫째 글") },
      { id: "m2", path: "/tmp/a.png", ts: 2, note: note("둘째 글") },
    ]);
    const group = {
      key: "/tmp/a.png",
      ref: "/tmp/a.png",
      src: "path" as const,
      boxes: [{ n: 1, x: 10, y: 10, w: 40, h: 30, text: "자리" }],
      marked: "/tmp/marked.png",
    };
    mount(
      <>
        <RegionNotes groups={[group]} agent="bot" messageId="m1" />
        <RegionNotes groups={[{ ...group, boxes: [{ ...group.boxes[0], text: "자리 2" }] }]} agent="bot" messageId="m2" />
      </>,
    );
    await act(async () => {
      document.querySelectorAll<HTMLButtonElement>(".region-row")[1]?.click();
      await Promise.resolve();
    });
    await loadPicture();
    expect(document.querySelector(".img-region-pop.is-read")?.textContent).toContain("둘째 글");
    expect(document.querySelector(".img-region-pop.is-read")?.textContent).not.toContain("첫째 글");
  });

  it("draws marks on a web picture from its address", async () => {
    const url = "https://cdn.example/a.png";
    const sent = quote(url, [{ n: 1, x: 4, y: 4, w: 20, h: 16, text: "주소의 글" }], NOW, "web");
    mount(
      <MediaPreview shots={[{ src: url, alt: "a", kind: "image" }]} start={0} onClose={() => {}} sent={{ quotes: [sent] }} />,
    );
    await loadPicture();
    expect(document.querySelectorAll(".img-region.is-sent")).toHaveLength(1);
    expect(document.querySelector(".img-preview-frame img")?.getAttribute("src")).toBe(url);
    hover(document.querySelector(".img-region.is-sent")!, "mouseover");
    expect(document.querySelector(".img-region-pop.is-read")?.textContent).toContain("주소의 글");
  });

  it("hides another note while a new one is being written, and numbers the new box after the sent ones", async () => {
    const sent = quote("/tmp/a.png", [{ n: 4, x: 10, y: 10, w: 30, h: 20, text: "보낸 글" }], NOW);
    mount(<MediaPreview shots={[shot()]} start={0} onClose={() => {}} sent={{ quotes: [sent] }} />);
    await loadPicture();
    const sentBox = document.querySelector<HTMLElement>(".img-region.is-sent");
    if (!sentBox) throw new Error("no sent box");
    await dragOn(sentBox, [12, 12], [80, 50]);
    expect(document.querySelector(".img-region-pop textarea")).not.toBeNull();
    expect(document.querySelector(".img-region-pop.is-read")).toBeNull();
    expect(document.querySelector(".img-region:not(.is-sent) button")?.textContent).toBe("5");
    hover(sentBox, "mouseover");
    expect(document.querySelector(".img-region-pop.is-read")).toBeNull();
  });

  it("paints every sent box, including thirty, and ignores a quote of another file", async () => {
    const many = quote(
      "/tmp/a.png",
      Array.from({ length: 30 }, (_, i) => ({ n: i + 1, x: i, y: i, w: 12, h: 10, text: `글 ${i + 1}` })),
      NOW,
    );
    const other = quote("/tmp/b.png", [{ n: 1, x: 0, y: 0, w: 10, h: 10, text: "다른 그림" }], NOW);
    mount(<MediaPreview shots={[shot()]} start={0} onClose={() => {}} sent={{ quotes: [other, many] }} />);
    await loadPicture();
    expect(document.querySelectorAll(".img-region.is-sent")).toHaveLength(30);
    expect(document.body.textContent).not.toContain("다른 그림");
    const frame = document.querySelector(".img-preview-frame");
    expect(frame?.contains(document.querySelector(".img-region.is-sent"))).toBe(true);
  });

  it("paints marks when they arrive, without remounting the picture", async () => {
    let deliver: (rows: PictureQuote[]) => void = () => {};
    vi.spyOn(api, "pictureQuotes").mockReturnValue(new Promise((resolve) => {
      deliver = resolve;
    }));
    mount(<MediaPreview shots={[shot()]} start={0} onClose={() => {}} sent={{ agent: "bot-a" }} />);
    const img = await loadPicture();
    expect(document.querySelector(".img-region")).toBeNull();
    expect(document.querySelector<HTMLButtonElement>(".is-region")?.disabled).toBe(true);
    await act(async () => {
      deliver([quote("/tmp/a.png", [{ n: 1, x: 4, y: 4, w: 20, h: 16, text: "늦게" }], NOW)]);
    });
    expect(document.querySelector(".img-region.is-sent button")?.textContent).toBe("1");
    expect(document.querySelector(".img-preview-frame img")).toBe(img);
  });

  it("returns a picture to its own start when the album moves on", async () => {
    const sent = quote("/tmp/a.png", [{ n: 1, x: 4, y: 4, w: 20, h: 16, text: "하나" }], NOW);
    mount(
      <MediaPreview
        shots={[shot(), shot("/tmp/b.png", "/b.png")]}
        start={0}
        onClose={() => {}}
        sent={{ quotes: [sent] }}
      />,
    );
    await loadPicture();
    expect(document.querySelector(".is-region")?.className).toContain("is-on");
    act(() => document.querySelector<HTMLButtonElement>(".img-preview-edge.is-next")?.click());
    await loadPicture();
    expect(document.querySelector(".img-region")).toBeNull();
    expect(document.querySelector(".is-region")?.className).not.toContain("is-on");
  });

  it("hides sent boxes on the computer when Select is turned off", async () => {
    const sent = quote("/tmp/a.png", [{ n: 2, x: 4, y: 4, w: 20, h: 16, text: "숨길 글" }], NOW);
    mount(<MediaPreview shots={[shot()]} start={0} onClose={() => {}} sent={{ quotes: [sent] }} />);
    await loadPicture();
    expect(document.querySelectorAll(".img-region.is-sent")).toHaveLength(1);
    act(() => document.querySelector<HTMLButtonElement>(".is-region")?.click());
    expect(document.querySelector(".img-region")).toBeNull();
    const button = document.querySelector<HTMLButtonElement>(".is-region");
    expect(button?.className).toContain("is-hide");
    expect(button?.title).toBe("영역 1개 숨김");
    expect(button?.getAttribute("aria-label")).toBe("영역 1개 숨김");
    expect(button?.getAttribute("aria-pressed")).toBe("false");
    expect(document.querySelector(".img-region-badge")?.textContent).toBe("1");
    act(() => button?.click());
    expect(document.querySelectorAll(".img-region.is-sent")).toHaveLength(1);
  });

  it("views, draws, and hides on a phone", async () => {
    phone = true;
    const sent = quote("/tmp/a.png", [{ n: 1, x: 4, y: 4, w: 20, h: 16, text: "폰" }], NOW);
    mount(<MediaPreview shots={[shot()]} start={0} onClose={() => {}} sent={{ quotes: [sent] }} />);
    await loadPicture();
    const button = document.querySelector<HTMLButtonElement>(".is-region");
    expect(button?.className).toContain("is-view");
    expect(button?.title).toBe("영역 1개 보는 중");
    expect(button?.getAttribute("aria-label")).toBe("영역 1개 보는 중");
    expect(button?.getAttribute("aria-pressed")).toBe("false");
    expect(document.querySelector(".img-region-badge")?.textContent).toBe("1");
    act(() => button?.click());
    expect(document.querySelector(".is-region")?.className).toContain("is-on");
    expect(document.querySelector(".is-region")?.getAttribute("aria-label")).toBe("영역 그리는 중");
    expect(document.querySelector(".is-region")?.getAttribute("aria-pressed")).toBe("true");
    expect(document.querySelector(".img-preview-name")?.textContent).toBe("손가락으로 끌어서 영역을 그려요.");
    act(() => document.querySelector<HTMLButtonElement>(".bar-more")?.click());
    const hide = [...document.querySelectorAll<HTMLButtonElement>(".img-preview-more button")].find((el) =>
      el.textContent?.includes("영역 숨기기"),
    );
    act(() => hide?.click());
    expect(document.querySelector(".img-region")).toBeNull();
    expect(document.querySelector(".is-region")?.className).toContain("is-hide");
    act(() => document.querySelector<HTMLButtonElement>(".is-region")?.click());
    expect(document.querySelector(".is-region")?.className).toContain("is-view");
    expect(document.querySelectorAll(".img-region.is-sent")).toHaveLength(1);
  });
});
