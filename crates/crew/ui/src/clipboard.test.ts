/**
 * @vitest-environment happy-dom
 */
import { describe, expect, it, vi } from "vitest";

vi.mock("./web", () => ({ isWeb: () => true }));
import { canWriteClipboardImage, readClipboard, writeClipboardImage, type ClipboardPicture } from "./clipboard";

const write = vi.fn(async (_items: ClipboardItem[]) => undefined);

Object.defineProperty(navigator, "clipboard", {
  configurable: true,
  value: { readText: async () => "API_KEY=1", write },
});

const png = new Blob([Uint8Array.from([1, 2, 3])], { type: "image/png" });
const picture: ClipboardPicture = {
  rgba: new Uint8Array([255, 0, 0, 255]),
  width: 1,
  height: 1,
  png,
};

describe("clipboard", () => {
  it("reads through the browser on the phone", async () => {
    expect(await readClipboard()).toBe("API_KEY=1");
  });

  it("starts the browser write before the picture is encoded", async () => {
    write.mockClear();
    let settled = false;
    const pending = new Promise<ClipboardPicture>((resolve) => {
      setTimeout(() => {
        settled = true;
        resolve(picture);
      }, 0);
    });
    const writing = writeClipboardImage(pending);
    expect(write).toHaveBeenCalledTimes(1);
    expect(settled).toBe(false);
    const items = write.mock.calls[0][0];
    expect(items[0].types).toContain("image/png");
    await writing;
    const copied = await items[0].getType("image/png");
    expect(copied.type).toBe("image/png");
    expect(copied.size).toBe(png.size);
  });

  it("rejects instead of throwing when the page has no clipboard", async () => {
    const saved = navigator.clipboard;
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: undefined });
    try {
      expect(canWriteClipboardImage()).toBe(false);
      const writing = writeClipboardImage(Promise.resolve(picture));
      await expect(writing).rejects.toThrow("clipboard");
    } finally {
      Object.defineProperty(navigator, "clipboard", { configurable: true, value: saved });
    }
  });
});
