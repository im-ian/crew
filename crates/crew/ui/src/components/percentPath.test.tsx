/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("../transport", async (real) => ({
  ...(await real<typeof import("../transport")>()),
  fileSrc: (path: string) => `asset://localhost${path}`,
}));

import { api } from "../api";
import { thumbSrc } from "../answerFiles";
import type { PathKind } from "../dropAttach";
import { LocaleProvider } from "../LocaleContext";
import { chatAlbum, mediaKey, PictureAlbumProvider } from "../pictureAlbum";
import type { ChatMessage } from "../types";
import { MdBody } from "./MdBody";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const SPACE = "/Users/me/Application Support/a.png";
const WRITTEN = "/Users/me/Application%20Support/a.png";

let root: Root | undefined;
let host: HTMLDivElement;

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  host?.remove();
  vi.restoreAllMocks();
});

async function draw(text: string) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root!.render(
      <LocaleProvider>
        <MdBody text={text} agents={[]} />
      </LocaleProvider>,
    );
  });
}

describe("a picture whose path spells a space as %20", () => {
  it("waits for which file is there instead of showing a broken picture", async () => {
    let answer: (kinds: PathKind[]) => void = () => {};
    vi.spyOn(api, "pathKinds").mockImplementation(() => new Promise((resolve) => (answer = resolve)));
    await draw(`![그림](${WRITTEN})`);
    expect(host.querySelector(".md-img-wait")).not.toBeNull();
    expect(host.querySelector("img")).toBeNull();
    await act(async () => {
      answer(["missing"]);
    });
    expect(host.querySelector("img")?.getAttribute("src")).toBe(`asset://localhost${SPACE}`);
  });

  it("loads the file with the space when nothing is named with the percent spelling", async () => {
    vi.spyOn(api, "pathKinds").mockResolvedValue(["missing"]);
    await draw(`![그림](${WRITTEN})`);
    const img = host.querySelector("img");
    expect(img?.getAttribute("src")).toBe(`asset://localhost${SPACE}`);
    expect(img?.getAttribute("data-file")).toBe(SPACE);
  });

  it("keeps a file whose name really contains %20", async () => {
    vi.spyOn(api, "pathKinds").mockResolvedValue(["file"]);
    await draw(`![그림](${WRITTEN})`);
    const img = host.querySelector("img");
    expect(img?.getAttribute("src")).toBe(`asset://localhost${WRITTEN}`);
    expect(img?.getAttribute("data-file")).toBe(WRITTEN);
  });

  it("copies and opens a linked file at the same path", async () => {
    vi.spyOn(api, "pathKinds").mockResolvedValue(["missing"]);
    await draw("[노트](/Users/me/Application%20Support/a.md)");
    expect(host.querySelector("[data-file]")?.getAttribute("data-file")).toBe("/Users/me/Application Support/a.md");
  });

  it("keeps a saved thumbnail path whose name really contains %20", () => {
    (window as unknown as { __TAURI_INTERNALS__: { convertFileSrc: (path: string) => string } }).__TAURI_INTERNALS__ = {
      convertFileSrc: (path: string) => `asset://localhost${path}`,
    };
    const src = thumbSrc(new File(["x"], "a%20b.png", { type: "image/png" }), "/tmp/a%20b.png");
    expect(src).toBe("asset://localhost/tmp/a%20b.png");
  });

  it("pages the viewer onto the file whose name really contains %20", async () => {
    vi.spyOn(api, "pathKinds").mockResolvedValue(["file"]);
    const messages: ChatMessage[] = [
      { id: "1", role: "user", from: "user", ts: 1, text: "![하나](/tmp/a%20b.png)" },
      { id: "2", role: "assistant", from: "bot", ts: 2, text: "![둘](/tmp/c.png)" },
    ];
    const album = chatAlbum(messages, { agents: [], current: null, sideNotes: false });
    host = document.createElement("div");
    host.id = "root";
    document.body.appendChild(host);
    root = createRoot(host);
    await act(async () => {
      root!.render(
        <LocaleProvider>
          <PictureAlbumProvider album={album}>
            <MdBody text={messages[0].text} agents={[]} albumKey={mediaKey("1", 0)} />
          </PictureAlbumProvider>
        </LocaleProvider>,
      );
    });
    const img = host.querySelector("img");
    expect(img?.getAttribute("src")).toBe("asset://localhost/tmp/a%20b.png");
    await act(async () => {
      img?.click();
    });
    const shown = () => document.querySelector(".img-preview img")?.getAttribute("src");
    expect(shown()).toBe("asset://localhost/tmp/a%20b.png");
    expect(document.querySelector(".img-preview-count")?.textContent).toBe("1 / 2");
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    });
    expect(shown()).toBe("asset://localhost/tmp/c.png");
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true }));
    });
    expect(shown()).toBe("asset://localhost/tmp/a%20b.png");
  });
});
