/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { pictureQuote } from "../reply";
import { PictureQuote, quoteKind } from "./PictureQuote";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});
vi.mock("../clipboard", () => ({ writeClipboardImage: vi.fn(), canWriteClipboardImage: () => false }));
vi.mock("../transport", () => {
  // A `\` in the test page's image address fires error immediately, which is
  // the "picture is gone" state. The app's file bridge encodes the path.
  const fileSrc = (path: string) =>
    path.includes("\\") ? `https://files.test/${encodeURIComponent(path)}` : `asset://localhost${encodeURI(path)}`;
  return { fileSrc, knownFileSrc: fileSrc };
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

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
});

const quote = (snippet: string) => pictureQuote({ from: "picture", snippet })!;

describe("the quote of a picture a reply is about", () => {
  it("shows the thumbnail, says it is a reply to the picture, and names the file", () => {
    mount(<PictureQuote quote={quote("/Users/me/화면 캡처.png")} />);
    const button = host!.querySelector("button.reply-quote.is-picture") as HTMLButtonElement;
    expect(button.disabled).toBe(false);
    expect(host!.querySelector(".reply-quote-thumb img")?.getAttribute("src")).toBe(
      "asset://localhost/Users/me/%ED%99%94%EB%A9%B4%20%EC%BA%A1%EC%B2%98.png",
    );
    expect(host!.querySelector(".reply-quote-who")?.textContent).toBe("사진");
    expect(host!.querySelector(".reply-quote-text")?.textContent).toBe("화면 캡처.png");
    expect(button.getAttribute("aria-label")).toBe("사진에 답장: 화면 캡처.png (사진 다시 보기)");
  });

  it("opens that picture in the preview when pressed, and closes it again", () => {
    mount(<PictureQuote quote={quote("/Users/me/a.png")} />);
    expect(document.querySelector(".img-preview")).toBeNull();
    act(() => (host!.querySelector("button.reply-quote") as HTMLElement).click());
    expect(document.querySelector(".img-preview img")?.getAttribute("src")).toBe("asset://localhost/Users/me/a.png");
    expect(document.querySelector(".img-preview-name")?.textContent).toBe("a.png");
    act(() => (document.querySelector(".img-preview .close-btn") as HTMLElement).click());
    expect(document.querySelector(".img-preview")).toBeNull();
  });

  it("says 사진 없음 where the thumbnail was when the picture is gone, and does not open", () => {
    mount(<PictureQuote quote={quote("/Users/me/deleted.png")} />);
    const img = host!.querySelector(".reply-quote-thumb img") as HTMLImageElement;
    act(() => {
      img.dispatchEvent(new Event("error"));
    });
    expect(host!.querySelector(".reply-quote-thumb img")).toBeNull();
    expect(host!.querySelector(".reply-quote-who")?.textContent).toBe("사진 없음");
    const button = host!.querySelector("button.reply-quote") as HTMLButtonElement;
    expect(button.disabled).toBe(true);
    // The name stays, so the reader still knows which picture it was.
    expect(host!.querySelector(".reply-quote-text")?.textContent).toBe("deleted.png");
  });

  it("shows a Windows picture by the file name, not as a missing picture", () => {
    mount(<PictureQuote quote={quote("C:\\Users\\me\\a.png")} />);
    const button = host!.querySelector("button.reply-quote") as HTMLButtonElement;
    expect(button.disabled).toBe(false);
    expect(host!.querySelector(".reply-quote-who")?.textContent).toBe("사진");
    expect(host!.querySelector(".reply-quote-text")?.textContent).toBe("a.png");
    expect(host!.querySelector(".reply-quote-thumb img")?.getAttribute("src")).toBe(
      "https://files.test/C%3A%5CUsers%5Cme%5Ca.png",
    );
  });

  it("has nothing to show for a picture known only by its name", () => {
    mount(<PictureQuote quote={quote("노을")} />);
    expect(host!.querySelector(".reply-quote-who")?.textContent).toBe("사진 없음");
    expect((host!.querySelector("button.reply-quote") as HTMLButtonElement).disabled).toBe(true);
  });

  it("draws a clip or a file without a thumbnail", () => {
    mount(<PictureQuote quote={quote("/Users/me/clip.mp4")} />);
    expect(host!.querySelector(".reply-quote-thumb img")).toBeNull();
    expect(host!.querySelector(".reply-quote-thumb svg")).not.toBeNull();
  });

  it("tells a picture, a clip, a sound and anything else apart by its name", () => {
    expect(quoteKind("a.PNG")).toBe("image");
    expect(quoteKind("a.mov")).toBe("video");
    expect(quoteKind("a.m4a")).toBe("audio");
    expect(quoteKind("a.xlsx")).toBeNull();
  });
});
