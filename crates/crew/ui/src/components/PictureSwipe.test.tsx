/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { chatAlbum, mediaKey, PictureAlbumProvider } from "../pictureAlbum";
import type { ChatMessage } from "../types";
import { MdBody } from "./MdBody";
import { MediaPreview, type Shot } from "./MediaPreview";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});
vi.mock("../clipboard", () => ({
  writeClipboardImage: vi.fn(async () => {}),
  canWriteClipboardImage: () => false,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function mount(node: ReactNode) {
  host = document.createElement("div");
  host.id = "root";
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
});

const shots: Shot[] = [
  { src: "https://example.com/a.png", alt: "하나", kind: "image" },
  { src: "https://example.com/b.png", alt: "둘", kind: "image" },
  { src: "https://example.com/c.png", alt: "셋", kind: "image" },
];

async function press(key: string) {
  await act(async () => {
    window.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
    await Promise.resolve();
  });
}

function count(): string {
  return document.querySelector(".img-preview-count")?.textContent ?? "";
}

function src(): string {
  return document.querySelector(".img-preview img")?.getAttribute("src") ?? "";
}

describe("picture paging", () => {
  it("steps with the arrow keys, the edge buttons and a sideways stroke, and bounces at the end", async () => {
    mount(<MediaPreview shots={shots} start={0} onClose={() => {}} />);
    expect(count()).toBe("1 / 3");
    await press("ArrowRight");
    expect(src()).toBe(shots[1].src);
    expect(count()).toBe("2 / 3");
    expect(document.querySelector(".img-preview-motion")?.classList.contains("is-next")).toBe(true);
    await act(async () => {
      document.querySelector<HTMLButtonElement>("[aria-label='다음 이미지']")?.click();
      await Promise.resolve();
    });
    expect(count()).toBe("3 / 3");
    await press("ArrowRight");
    expect(count()).toBe("3 / 3");
    expect(document.querySelector(".img-preview-motion")?.classList.contains("is-bounce-next")).toBe(true);

    const stage = document.querySelector(".img-preview");
    if (!stage) throw new Error("no preview");
    await act(async () => {
      stage.dispatchEvent(new WheelEvent("wheel", { deltaX: -80, deltaY: 0, bubbles: true, cancelable: true }));
      await Promise.resolve();
    });
    expect(count()).toBe("2 / 3");
  });

  it("does not page while zoomed, and a swipe stays put while Select is on", async () => {
    mount(<MediaPreview shots={shots} start={0} onClose={() => {}} />);
    await press("+");
    expect(document.querySelector(".img-preview")?.classList.contains("is-zoomed")).toBe(true);
    await press("ArrowRight");
    expect(count()).toBe("1 / 3");
    expect(document.querySelector("[aria-label='다음 이미지']")).toBeNull();
    await press("0");
    act(() => {
      document.querySelector<HTMLButtonElement>("[aria-label='영역 선택']")?.click();
    });
    // Drawing blocks a swipe. The arrows still change the picture.
    const stage = document.querySelector(".img-preview");
    if (!stage) throw new Error("no preview");
    await act(async () => {
      stage.dispatchEvent(new WheelEvent("wheel", { deltaX: 80, deltaY: 0, bubbles: true, cancelable: true }));
      await Promise.resolve();
    });
    expect(count()).toBe("1 / 3");
    await press("ArrowRight");
    expect(count()).toBe("2 / 3");
    expect(document.querySelector("[role='alertdialog']")).toBeNull();
  });

  it("asks before a swipe drops drawn regions, and keeps them when cancelled", async () => {
    mount(<MediaPreview shots={shots} start={0} onClose={() => {}} />);
    const img = document.querySelector<HTMLImageElement>(".img-preview-frame img");
    if (!img) throw new Error("no picture");
    Object.defineProperty(img, "naturalWidth", { configurable: true, value: 400 });
    Object.defineProperty(img, "naturalHeight", { configurable: true, value: 200 });
    img.getBoundingClientRect = () =>
      ({ left: 0, top: 0, right: 200, bottom: 100, width: 200, height: 100, x: 0, y: 0, toJSON() {} }) as DOMRect;
    await act(async () => {
      img.dispatchEvent(new Event("load"));
    });
    act(() => document.querySelector<HTMLButtonElement>("[aria-label='영역 선택']")?.click());
    const frame = document.querySelector(".img-preview-frame");
    if (!frame) throw new Error("no frame");
    const at = (type: string, x: number, y: number) =>
      frame.dispatchEvent(
        new PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, pointerId: 1, button: 0 }),
      );
    act(() => {
      at("pointerdown", 10, 10);
      at("pointermove", 110, 60);
      at("pointerup", 110, 60);
    });
    expect(document.querySelectorAll(".img-region button")).toHaveLength(1);
    act(() => document.querySelector<HTMLButtonElement>("[aria-label='영역 선택']")?.click());
    await press("ArrowRight");
    expect(count()).toBe("1 / 3");
    const ask = document.querySelector("[role='alertdialog']");
    expect(ask?.textContent).toContain("그린 영역을 버리고 넘길까요?");
    act(() => ask?.querySelectorAll("button")[1]?.click());
    expect(document.querySelector("[role='alertdialog']")).toBeNull();
    expect(document.querySelectorAll(".img-region button")).toHaveLength(1);
    await press("ArrowRight");
    await act(async () => {
      document.querySelector("[role='alertdialog']")?.querySelector("button")?.click();
      await Promise.resolve();
    });
    expect(count()).toBe("2 / 3");
    expect(document.querySelector(".img-region")).toBeNull();
  });

  it("opens a chat picture onto the conversation, so the next one can be another message", async () => {
    const messages: ChatMessage[] = [
      { id: "1", role: "user", from: "user", ts: 1, text: "![하나](https://example.com/a.png)\n![둘](https://example.com/b.png)" },
      { id: "2", role: "assistant", from: "bot", ts: 2, text: "![셋](https://example.com/c.png)" },
    ];
    const album = chatAlbum(messages, { agents: [], current: null, sideNotes: false });
    mount(
      <PictureAlbumProvider album={album}>
        <MdBody text={messages[0].text} agents={[]} albumKey={mediaKey("1", 0)} />
      </PictureAlbumProvider>,
    );
    const first = document.querySelector<HTMLElement>(".md-gallery img, img[role='button']");
    if (!first) throw new Error("no picture");
    act(() => first.click());
    expect(count()).toBe("1 / 3");
    await press("ArrowRight");
    expect(src()).toBe("https://example.com/b.png");
    await press("ArrowRight");
    expect(src()).toBe("https://example.com/c.png");
    expect(count()).toBe("3 / 3");
  });
});
