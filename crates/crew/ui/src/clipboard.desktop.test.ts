/**
 * @vitest-environment happy-dom
 */
import { describe, expect, it, vi } from "vitest";

vi.mock("./web", () => ({ isWeb: () => false }));

const writeImage = vi.hoisted(() => vi.fn(async () => undefined));
const close = vi.hoisted(() => vi.fn(async () => undefined));
const imageNew = vi.hoisted(() =>
  vi.fn(async (_rgba: Uint8Array, _width: number, _height: number) => ({ close })),
);

vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ writeImage }));
vi.mock("@tauri-apps/api/image", () => ({
  Image: {
    new: (rgba: Uint8Array, width: number, height: number) => imageNew(rgba, width, height),
  },
}));

import { writeClipboardImage, type ClipboardPicture } from "./clipboard";

const picture: ClipboardPicture = {
  rgba: new Uint8Array([255, 0, 0, 255]),
  width: 1,
  height: 1,
  png: new Blob(["png"], { type: "image/png" }),
};

describe("clipboard on the desktop", () => {
  it("writes raw pixels, then releases the image", async () => {
    writeImage.mockClear();
    close.mockClear();
    imageNew.mockClear();
    await writeClipboardImage(picture);
    expect(imageNew).toHaveBeenCalledWith(picture.rgba, 1, 1);
    expect(writeImage).toHaveBeenCalledTimes(1);
    expect(close).toHaveBeenCalledTimes(1);
  });

  it("releases the image when the write fails", async () => {
    close.mockClear();
    writeImage.mockRejectedValueOnce(new Error("no"));
    await expect(writeClipboardImage(picture)).rejects.toThrow("no");
    expect(close).toHaveBeenCalledTimes(1);
  });
});
