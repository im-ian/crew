/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { readFileSync } from "node:fs";
import { setPreviewSubject } from "../previewNote";
import { api } from "../api";
import { orientCanvas } from "../pictureCopy";
import { MediaPreview, composerInset } from "./MediaPreview";
import { primeShownMedia, resetShownMedia } from "../hiddenMedia";

const writeClipboardImage = vi.hoisted(() =>
  vi.fn(async (picture: Promise<{ width: number; height: number }>) => {
    await picture;
  }),
);
const canWriteClipboardImage = vi.hoisted(() => vi.fn(() => true));

vi.mock("../clipboard", () => ({ writeClipboardImage, canWriteClipboardImage }));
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

function mount(node: ReactNode) {
  host = document.createElement("div");
  host.id = "root";
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

function box(top: number, bottom: number): DOMRect {
  return {
    x: 0,
    y: top,
    top,
    left: 0,
    right: 800,
    bottom,
    width: 800,
    height: bottom - top,
    toJSON() {
      return {};
    },
  } as DOMRect;
}

function press(key: string, extra: KeyboardEventInit = {}, target: EventTarget = window) {
  const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...extra });
  act(() => target.dispatchEvent(event));
  return event;
}

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  writeClipboardImage.mockClear();
  canWriteClipboardImage.mockReturnValue(true);
  resetShownMedia();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("orientCanvas", () => {
  it("turns clockwise, the same way the preview's CSS rotate does", () => {
    const ops: string[] = [];
    const ctx = {
      translate: (x: number, y: number) => ops.push(`t ${x} ${y}`),
      rotate: (r: number) => ops.push(`r ${r}`),
    };
    orientCanvas(ctx, 4, 2, 0);
    expect(ops).toEqual([]);
    orientCanvas(ctx, 4, 2, 1);
    expect(ops).toEqual(["t 2 0", `r ${Math.PI / 2}`]);
    ops.length = 0;
    orientCanvas(ctx, 4, 2, 3);
    expect(ops).toEqual(["t 0 4", `r ${-Math.PI / 2}`]);
    ops.length = 0;
    orientCanvas(ctx, 4, 2, -1);
    expect(ops).toEqual(["t 0 4", `r ${-Math.PI / 2}`]);
  });
});

describe("composerInset", () => {
  it("is the height of the bar, which sits on the window's bottom edge while the preview is open", () => {
    expect(composerInset({ top: 700, bottom: 800 })).toBe(100);
    // Whichever half of a split it was under, it is lifted to the bottom, so it takes its own height.
    expect(composerInset({ top: 300, bottom: 400 })).toBe(100);
    expect(composerInset(null)).toBe(0);
  });
});

describe("the picture preview", () => {
  const shot = { src: "/a.png", alt: "노을", kind: "image" as const, path: "/tmp/a.png" };

  function stubRaster() {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => ({ ok: true, blob: async () => new Blob(["x"]) })),
    );
    vi.stubGlobal(
      "createImageBitmap",
      vi.fn(async () => ({ width: 4, height: 2, close() {} })),
    );
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({
      translate() {},
      rotate() {},
      drawImage() {},
      getImageData(_x: number, _y: number, w: number, h: number) {
        return { data: new Uint8ClampedArray(w * h * 4) };
      },
    } as unknown as CanvasRenderingContext2D);
    HTMLCanvasElement.prototype.toBlob = (cb) => {
      cb(new Blob(["png"], { type: "image/png" }));
    };
  }

  it("copies from the button, ⌘C, and Ctrl+C, and bakes a turn into the pixels", async () => {
    stubRaster();
    mount(<MediaPreview shots={[shot]} start={0} onClose={() => {}} />);
    const button = document.querySelector("[aria-label='클립보드에 복사']");
    if (!button) throw new Error("no copy button");
    await act(async () => {
      (button as HTMLButtonElement).click();
    });
    expect(writeClipboardImage).toHaveBeenCalledTimes(1);
    await expect(writeClipboardImage.mock.calls[0][0]).resolves.toMatchObject({ width: 4, height: 2 });
    expect(document.querySelector("[aria-label='복사됨']")).not.toBeNull();

    writeClipboardImage.mockClear();
    await act(async () => {
      press("c", { metaKey: true });
    });
    expect(writeClipboardImage).toHaveBeenCalledTimes(1);

    writeClipboardImage.mockClear();
    act(() => (document.querySelector("[aria-label='오른쪽으로 돌리기']") as HTMLButtonElement).click());
    await act(async () => {
      press("c", { ctrlKey: true });
    });
    expect(writeClipboardImage).toHaveBeenCalledTimes(1);
    await expect(writeClipboardImage.mock.calls[0][0]).resolves.toMatchObject({ width: 2, height: 4 });
  });

  it("leaves ⌘C and Space to the chat bar while it is being typed in", () => {
    const onClose = vi.fn();
    mount(<MediaPreview shots={[shot, { ...shot, src: "/b.png" }]} start={0} onClose={onClose} />);
    const split = document.createElement("div");
    split.className = "chat-split";
    const field = document.createElement("div");
    field.className = "composer-input";
    field.setAttribute("contenteditable", "true");
    field.textContent = "대비를 낮추면";
    const composer = document.createElement("form");
    composer.className = "composer";
    composer.appendChild(field);
    split.appendChild(composer);
    host?.appendChild(split);

    const copied = press("c", { metaKey: true }, field);
    expect(writeClipboardImage).not.toHaveBeenCalled();
    expect(copied.defaultPrevented).toBe(false);
    const spaced = new KeyboardEvent("keydown", { key: " ", bubbles: true, cancelable: true });
    act(() => field.dispatchEvent(spaced));
    expect(spaced.defaultPrevented).toBe(false);
  });

  function chatBar(extra = "") {
    const composer = document.createElement("form");
    composer.className = "composer";
    composer.innerHTML = `<div class="composer-input" contenteditable="true">대비를 낮추면</div>${extra}`;
    host?.appendChild(composer);
    return composer.querySelector<HTMLElement>(".composer-input")!;
  }

  it("closes on one Escape from the chat bar, and the bar never gets the key", () => {
    const onClose = vi.fn();
    mount(<MediaPreview shots={[shot]} start={0} onClose={onClose} />);
    const field = chatBar('<div class="reply-quote">답장</div>');
    // The bar's own Escape drops a reply or an edit.
    const heard = vi.fn();
    field.addEventListener("keydown", heard);

    expect(press("Escape", {}, field).defaultPrevented).toBe(true);
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(heard).not.toHaveBeenCalled();
    expect(field.textContent).toBe("대비를 낮추면");
  });

  it("leaves the Escape that ends a composition to the text", () => {
    const onClose = vi.fn();
    mount(<MediaPreview shots={[shot]} start={0} onClose={onClose} />);
    const field = chatBar();
    press("Escape", { isComposing: true }, field);
    press("Escape", { keyCode: 229 }, field);
    expect(onClose).not.toHaveBeenCalled();
  });

  it.each([
    ["a mention or skill list", '<div class="mention-menu"></div>'],
    ["the + menu", '<div class="plus-menu"></div>'],
  ])("lets %s in the chat bar take Escape first", (_name, menu) => {
    const onClose = vi.fn();
    mount(<MediaPreview shots={[shot]} start={0} onClose={onClose} />);
    const field = chatBar(menu);
    const heard = vi.fn();
    field.addEventListener("keydown", heard);
    press("Escape", {}, field);
    expect(heard).toHaveBeenCalledTimes(1);
    expect(onClose).not.toHaveBeenCalled();
  });

  it("closes when a list is left open in a bar that no longer has the keys", () => {
    const onClose = vi.fn();
    mount(<MediaPreview shots={[shot]} start={0} onClose={onClose} />);
    chatBar('<div class="mention-menu"></div>');
    press("Escape");
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("lets a confirm drawn over the picture answer Escape", () => {
    const onClose = vi.fn();
    mount(<MediaPreview shots={[shot]} start={0} onClose={onClose} />);
    const confirm = document.createElement("div");
    confirm.className = "confirm-over";
    document.body.appendChild(confirm);
    press("Escape");
    expect(onClose).not.toHaveBeenCalled();
  });

  it("keeps Escape from the card the picture was opened from", () => {
    const onClose = vi.fn();
    const onCardKey = vi.fn();
    mount(
      <div onKeyDown={onCardKey}>
        <textarea />
        <MediaPreview shots={[shot]} start={0} onClose={onClose} />
      </div>,
    );
    press("Escape", {}, document.querySelector("textarea")!);
    press("Escape", {}, document.querySelector(".img-preview-close")!);
    expect(onClose).toHaveBeenCalledTimes(2);
    expect(onCardKey).not.toHaveBeenCalled();
  });

  it("drops the hand when Space is released in the chat bar", () => {
    mount(<MediaPreview shots={[shot]} start={0} onClose={() => {}} />);
    press(" ");
    expect(document.querySelector(".img-preview")?.classList.contains("is-space")).toBe(true);
    const field = document.createElement("div");
    field.setAttribute("contenteditable", "true");
    host?.appendChild(field);
    const up = new KeyboardEvent("keyup", { key: " ", bubbles: true, cancelable: true });
    act(() => field.dispatchEvent(up));
    expect(up.defaultPrevented).toBe(false);
    expect(document.querySelector(".img-preview")?.classList.contains("is-space")).toBe(false);
  });

  it("keeps the later copy when an earlier one finishes after it", async () => {
    stubRaster();
    const pending: Array<(blob: Blob | null) => void> = [];
    HTMLCanvasElement.prototype.toBlob = (cb) => {
      pending.push(cb);
    };
    mount(<MediaPreview shots={[shot]} start={0} onClose={() => {}} />);
    const button = document.querySelector("[aria-label='클립보드에 복사']") as HTMLButtonElement;
    await act(async () => {
      button.click();
    });
    await act(async () => {
      button.click();
    });
    expect(pending).toHaveLength(2);
    expect(writeClipboardImage).toHaveBeenCalledTimes(2);
    const first = writeClipboardImage.mock.calls[0][0];
    const second = writeClipboardImage.mock.calls[1][0];
    await act(async () => {
      pending[1](new Blob(["b"], { type: "image/png" }));
    });
    await expect(second).resolves.toMatchObject({ width: 4, height: 2 });
    expect(document.querySelector("[aria-label='복사됨']")).not.toBeNull();
    await act(async () => {
      pending[0](new Blob(["a"], { type: "image/png" }));
    });
    await expect(first).rejects.toThrow("stale");
    expect(document.querySelector("[aria-label='복사됨']")).not.toBeNull();
  });

  it("hides copy when the page has no image clipboard", () => {
    canWriteClipboardImage.mockReturnValue(false);
    mount(<MediaPreview shots={[shot]} start={0} onClose={() => {}} />);
    expect(document.querySelector("[aria-label='클립보드에 복사']")).toBeNull();
    press("c", { metaKey: true });
    expect(writeClipboardImage).not.toHaveBeenCalled();
  });

  it("keeps a selected caption on the browser's own copy", () => {
    mount(<MediaPreview shots={[{ ...shot, caption: "강남" }]} start={0} onClose={() => {}} />);
    const caption = document.querySelector(".img-preview-foot p");
    if (!caption) throw new Error("no caption");
    const range = document.createRange();
    range.selectNodeContents(caption);
    const sel = document.getSelection();
    sel?.removeAllRanges();
    sel?.addRange(range);
    press("c", { metaKey: true });
    expect(writeClipboardImage).not.toHaveBeenCalled();
  });

  it("does not offer a copy for a clip", () => {
    mount(
      <MediaPreview shots={[{ src: "/c.mp4", alt: "clip", kind: "video" }]} start={0} onClose={() => {}} />,
    );
    expect(document.querySelector("[aria-label='클립보드에 복사']")).toBeNull();
    press("c", { metaKey: true });
    expect(writeClipboardImage).not.toHaveBeenCalled();
  });

  it("leaves room for a chat bar that sits on the bottom, which the picture shrinks to fit", () => {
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
    vi.spyOn(host, "getBoundingClientRect").mockReturnValue(box(0, 800));
    vi.spyOn(composer, "getBoundingClientRect").mockReturnValue(box(700, 800));
    root = createRoot(mountPoint);
    act(() => {
      root?.render(<MediaPreview shots={[shot]} start={0} onClose={() => {}} />);
    });
    const preview = document.querySelector(".img-preview") as HTMLElement;
    expect(preview.classList.contains("has-composer")).toBe(true);
    expect(preview.style.getPropertyValue("--preview-composer")).toBe("100px");
    // The width the bar had is kept for when it moves to the middle, and let go on close.
    expect(document.documentElement.style.getPropertyValue("--preview-composer-w")).toBe("800px");
    act(() => root?.render(<div />));
    expect(document.documentElement.style.getPropertyValue("--preview-composer-w")).toBe("");
  });

  it("lifts the bar of a split's top half too, which now sits at the bottom whichever half it was under", () => {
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
    vi.spyOn(composer, "getBoundingClientRect").mockReturnValue(box(300, 400));
    root = createRoot(mountPoint);
    act(() => {
      root?.render(<MediaPreview shots={[shot]} start={0} onClose={() => {}} />);
    });
    const preview = document.querySelector(".img-preview") as HTMLElement;
    expect(preview.classList.contains("has-composer")).toBe(true);
    expect(preview.style.getPropertyValue("--preview-composer")).toBe("100px");
  });

  it("names the file under the picture, from its path or else its alt, and asks the chat bar about it", () => {
    mount(<MediaPreview shots={[shot, { src: "/b.png", alt: "저녁 노을", kind: "image" }]} start={0} onClose={() => {}} />);
    expect(document.querySelector(".img-preview-name")?.textContent).toBe("a.png");
    expect(document.querySelector(".img-preview-bar .img-preview-count")).toBeNull();
    expect(document.querySelector(".img-preview-caption .img-preview-count")?.textContent).toBe("1 / 2");
    expect(document.querySelector(".img-preview-title")).toBeNull();
    // The picture sits in its own room between the tools and the name.
    expect(document.querySelector(".img-preview > .img-preview-bar + .img-preview-cell img")).not.toBeNull();
    press("ArrowRight");
    expect(document.querySelector(".img-preview-name")?.textContent).toBe("저녁 노을");
    expect(document.querySelector(".img-preview-count")?.textContent).toBe("2 / 2");
  });

  it("keeps a gap on both sides of the count dot, since a leading space would collapse", () => {
    const css = readFileSync(`${process.cwd()}/src/styles.css`, "utf8");
    const at = css.indexOf(".img-preview-count::before {");
    expect(at).toBeGreaterThan(-1);
    const rule = css.slice(at, css.indexOf("}", at));
    expect(rule).toContain('content: "·"');
    expect(rule).toContain("margin-inline: 0.25em;");
    expect(rule).not.toContain('" ·');
  });

  it("leaves the place out for one picture, and for pictures that have no name", () => {
    mount(<MediaPreview shots={[shot]} start={0} onClose={() => {}} />);
    expect(document.querySelector(".img-preview-name")?.textContent).toBe("a.png");
    expect(document.querySelector(".img-preview-count")).toBeNull();
    const nameless = [
      { src: "/a.png", alt: "", kind: "image" as const },
      { src: "/b.png", alt: "", kind: "image" as const },
    ];
    act(() => {
      root?.render(<MediaPreview shots={nameless} start={0} onClose={() => {}} />);
    });
    expect(document.querySelector(".img-preview-name")).toBeNull();
    expect(document.querySelector(".img-preview-count")).toBeNull();
  });

  it("publishes the file's name for the chat bar while it is open, and takes it back on close", async () => {
    const { usePreviewNote } = await import("../previewNote");
    let noted: string | null = null;
    function Probe() {
      noted = usePreviewNote();
      return null;
    }
    mount(
      <>
        <Probe />
        <MediaPreview shots={[shot]} start={0} onClose={() => {}} />
      </>,
    );
    expect(noted).toBe("a.png");
    act(() => root?.render(<Probe />));
    expect(noted).toBeNull();
    setPreviewSubject(null);
  });
});

describe("the preview's layer", () => {
  const css = readFileSync(`${process.cwd()}/src/styles.css`, "utf8");
  const rule = (selector: string): string => {
    const at = css.indexOf(selector + " {");
    expect(at, selector).toBeGreaterThan(-1);
    return css.slice(at, css.indexOf("}", at));
  };

  it("covers the whole window, with the chat bar lifted over the scrim instead of the scrim stopping short", () => {
    const overlay = rule(".img-preview");
    expect(overlay).toContain("inset: 0;");
    expect(overlay).not.toMatch(/\bbottom:/);
    expect(overlay).toContain("calc(var(--preview-composer, 0px) + 16px)");
    const lift = rule("html:has(.img-preview.has-composer) .chat-split > .composer:not(.split-standin)");
    expect(lift).toContain("position: relative;");
    expect(lift).toMatch(/z-index: (8[1-9]|9\d);/);
  });

  it("puts the chat bar on the same middle axis as the tools, the picture and its name", () => {
    // The overlay centres its rows on the window's middle...
    const overlay = rule(".img-preview");
    expect(overlay).toContain("justify-items: center;");
    expect(overlay).toContain("inset: 0;");
    // ...and on a computer the bar is moved to that middle, at the width it had.
    const at = css.indexOf("@media (min-width: 641px) and (not ((hover: none) and (max-height: 500px))) {");
    expect(at).toBeGreaterThan(-1);
    const block = css.slice(at, css.indexOf("\n}\n", at));
    expect(block).toContain("html:has(.img-preview.has-composer) .chat-split > .composer:not(.split-standin)");
    expect(block).toContain("position: fixed;");
    expect(block).toContain("left: 50%;");
    expect(block).toContain("transform: translateX(-50%);");
    expect(block).toContain("width: min(max(var(--preview-composer-w, 100%), 480px), calc(100vw - 56px));");
    // The window's middle is the overlay's padding box, with the same 28px at each side.
    expect(overlay).toMatch(/padding: 16px 28px /);
  });

  it("keeps the mention and + menus over the picture", () => {
    expect(css).toMatch(/html:has\(\.img-preview\.has-composer\) :is\(\.mention-menu, \.plus-menu\) \{\s*z-index: 90;/);
  });
});

describe("a picture under a hidden folder in the preview", () => {
  const path = "/Users/me/proj/.claude/artifacts/shot.png";

  it("shows the copy the Mac made", () => {
    primeShownMedia(path, { path: "/crew/uploads/hidden-media/abc.png" });
    mount(<MediaPreview shots={[{ src: "asset://x/shot.png", alt: "", kind: "image", path }]} start={0} onClose={() => {}} />);
    const img = document.querySelector<HTMLImageElement>(".img-preview-cell img");
    expect(img?.getAttribute("src")).toBe("asset://localhost/crew/uploads/hidden-media/abc.png");
  });

  it("says why it cannot be shown, without a picture or a way to open it", () => {
    primeShownMedia(path, { reason: "sensitive" });
    mount(<MediaPreview shots={[{ src: "asset://x/shot.png", alt: "", kind: "image", path }]} start={0} onClose={() => {}} />);
    expect(document.querySelector(".img-preview-cell img")).toBeNull();
    const fail = document.querySelector(".img-preview-fail");
    expect(fail?.textContent).toContain(`민감한 폴더 안이라 보여 줄 수 없어요: ${path}`);
    expect(fail?.querySelector("button")).toBeNull();
  });
});

describe("a picture that does not load in the preview", () => {
  const path = "/Users/me/shots/gone.png";
  const shot = { src: `asset://localhost${path}`, alt: "", kind: "image" as const, path };
  const picture = () => document.querySelector<HTMLImageElement>(".img-preview-frame img");
  const fail = () => act(() => void picture()?.dispatchEvent(new Event("error")));

  it("says which file was not found, as the chat does, in place of an empty frame", () => {
    mount(<MediaPreview shots={[shot]} start={0} onClose={() => {}} />);
    expect(document.querySelector(".img-preview-fail")).toBeNull();
    fail();
    expect(picture()).toBeNull();
    const note = document.querySelector(".img-preview-cell .md-missing");
    expect(note?.textContent).toBe(`찾을 수 없어요: ${path}`);
    expect(note?.querySelector("svg")).not.toBeNull();
  });

  it("says a file Crew kept is gone, without a path the user never chose", () => {
    const kept = "/Users/me/Library/Application Support/crew/uploads/1-image_png";
    mount(<MediaPreview shots={[{ ...shot, path: kept }]} start={0} onClose={() => {}} />);
    fail();
    expect(document.querySelector(".md-missing")?.textContent).toBe("파일 없음");
  });

  it("says so for a picture from the web too", () => {
    mount(<MediaPreview shots={[{ src: "https://x.test/a.png", alt: "", kind: "image" }]} start={0} onClose={() => {}} />);
    fail();
    expect(document.querySelector(".img-preview-fail")?.textContent).toBe("이미지를 불러오지 못했어요.");
  });

  it("puts away the tools that need a picture, and keeps the way out to the file", () => {
    mount(<MediaPreview shots={[shot]} start={0} onClose={() => {}} />);
    const has = (label: string) => !!document.querySelector(`.img-preview-bar [aria-label="${label}"]`);
    const tools = ["image.rotateLeft", "image.zoomFit", "image.select", "image.copy"] as const;
    for (const key of tools) expect(has(translate("ko", key))).toBe(true);
    fail();
    for (const key of tools) expect(has(translate("ko", key))).toBe(false);
    expect(has(translate("ko", "image.openOut"))).toBe(true);
    writeClipboardImage.mockClear();
    press("c", { metaKey: true });
    expect(writeClipboardImage).not.toHaveBeenCalled();
  });

  it("shows the next picture, reads its size, and tries again on the way back", () => {
    const next = { ...shot, src: "asset://localhost/b.png", path: "/b.png" };
    mount(<MediaPreview shots={[shot, next]} start={0} onClose={() => {}} />);
    fail();
    press("ArrowRight");
    expect(document.querySelector(".md-missing")).toBeNull();
    const img = picture()!;
    expect(img.getAttribute("src")).toBe(next.src);
    // The size is read from the picture's own load, which a box needs.
    const added = vi.spyOn(img, "naturalWidth", "get").mockReturnValue(40);
    vi.spyOn(img, "naturalHeight", "get").mockReturnValue(30);
    added.mockClear();
    act(() => void img.dispatchEvent(new Event("load")));
    expect(added).toHaveBeenCalled();
    press("ArrowLeft");
    expect(picture()?.getAttribute("src")).toBe(shot.src);
  });

  it("asks once for a new copy of a picture under a hidden folder before saying so", async () => {
    const hidden = "/Users/me/proj/.claude/artifacts/shot.png";
    const mediaPaths = vi.spyOn(api, "mediaPaths").mockResolvedValue([{ path: "/crew/uploads/hidden-media/new.png" }]);
    primeShownMedia(hidden, { path: "/crew/uploads/hidden-media/old.png" });
    mount(<MediaPreview shots={[{ ...shot, path: hidden }]} start={0} onClose={() => {}} />);
    fail();
    await act(async () => {});
    expect(mediaPaths).toHaveBeenCalledWith([hidden]);
    expect(picture()?.getAttribute("src")).toBe("asset://localhost/crew/uploads/hidden-media/new.png");
    // That one does not load either, so it does not ask forever.
    fail();
    await act(async () => {});
    fail();
    expect(document.querySelector(".md-missing")).not.toBeNull();
    expect(mediaPaths).toHaveBeenCalledTimes(2);
    mediaPaths.mockRestore();
  });
});
