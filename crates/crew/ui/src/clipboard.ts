// The secret card reads text with readClipboard. A refusal throws, and the
// card falls back to ⌘V. The preview and the file menu copy a picture with
// copyPicture (pictureCopy.ts).
// The desktop app goes through Tauri's clipboard plugin. The phone's page goes
// through the browser, which may ask or refuse.
import { isWeb } from "./web";

export async function readClipboard(): Promise<string> {
  if (!isWeb()) {
    const { readText } = await import("@tauri-apps/plugin-clipboard-manager");
    return await readText();
  }
  return await navigator.clipboard.readText();
}

/** Row-major RGBA, plus a PNG of the same picture for the browser. */
export type ClipboardPicture = {
  rgba: Uint8Array;
  width: number;
  height: number;
  png: Blob;
};

/**
 * Puts a picture on the clipboard. Pass a promise when the pixels are not
 * ready yet: on the phone, `clipboard.write` has to start inside the click
 * or ⌘C, or the browser drops the gesture before the picture is encoded.
 * The desktop build has no PNG decoder, so it sends raw pixels.
 */
/** The phone page is often plain HTTP, and that origin has no clipboard at all. */
export function canWriteClipboardImage(): boolean {
  if (!isWeb()) return true;
  return typeof navigator.clipboard?.write === "function";
}

export function writeClipboardImage(picture: ClipboardPicture | Promise<ClipboardPicture>): Promise<void> {
  const pending = Promise.resolve(picture);
  if (isWeb()) {
    const write = navigator.clipboard?.write;
    // A missing API throws before it returns a promise, which the preview cannot catch.
    if (!write) return Promise.reject(new Error("clipboard"));
    return write.call(navigator.clipboard, [
      new ClipboardItem({ "image/png": pending.then((item) => item.png) }),
    ]);
  }
  return pending.then(writeDesktopImage);
}

async function writeDesktopImage(picture: ClipboardPicture): Promise<void> {
  const { writeImage } = await import("@tauri-apps/plugin-clipboard-manager");
  const { Image } = await import("@tauri-apps/api/image");
  const image = await Image.new(picture.rgba, picture.width, picture.height);
  try {
    await writeImage(image);
  } finally {
    await image.close();
  }
}
