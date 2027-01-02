// Copying a picture as a picture: the preview's button and ⌘C, and the file menu.
import { writeClipboardImage, type ClipboardPicture } from "./clipboard";
import { isWeb } from "./web";

/**
 * Turns the canvas so the next `drawImage(bitmap, 0, 0)` matches the preview's
 * `rotate(quarters * 90deg)`, which is clockwise. Zero leaves the canvas alone.
 */
export function orientCanvas(
  ctx: { translate: (x: number, y: number) => void; rotate: (radians: number) => void },
  width: number,
  height: number,
  quarters: number,
) {
  const q = ((quarters % 4) + 4) % 4;
  if (q === 1) {
    ctx.translate(height, 0);
    ctx.rotate(Math.PI / 2);
  } else if (q === 2) {
    ctx.translate(width, height);
    ctx.rotate(Math.PI);
  } else if (q === 3) {
    ctx.translate(0, width);
    ctx.rotate(-Math.PI / 2);
  }
}

/** The picture as it is on screen, turned quarters included, ready to copy. */
async function rasterize(src: string, quarters: number): Promise<ClipboardPicture> {
  const res = await fetch(src);
  if (!res.ok) throw new Error(String(res.status));
  const bitmap = await createImageBitmap(await res.blob());
  try {
    const q = ((quarters % 4) + 4) % 4;
    const odd = q % 2 === 1;
    const canvas = document.createElement("canvas");
    canvas.width = odd ? bitmap.height : bitmap.width;
    canvas.height = odd ? bitmap.width : bitmap.height;
    if (canvas.width === 0 || canvas.height === 0) throw new Error("empty");
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("no canvas");
    orientCanvas(ctx, bitmap.width, bitmap.height, q);
    ctx.drawImage(bitmap, 0, 0);
    const png = await new Promise<Blob>((resolve, reject) => {
      canvas.toBlob((blob) => (blob ? resolve(blob) : reject(new Error("png"))), "image/png");
    });
    // The phone only needs the PNG. Raw pixels are what the desktop clipboard takes.
    const rgba = isWeb()
      ? new Uint8Array()
      : new Uint8Array(ctx.getImageData(0, 0, canvas.width, canvas.height).data);
    return { rgba, width: canvas.width, height: canvas.height, png };
  } finally {
    bitmap.close();
  }
}

let latestCopy = 0;

/**
 * Puts the picture at `src` on the clipboard, turned `quarters`. A slower
 * earlier copy does not replace a later one, and resolves false. Call it inside
 * the press: `src` may still be on its way.
 */
export function copyPicture(src: string | Promise<string>, quarters = 0): Promise<boolean> {
  const gen = ++latestCopy;
  const picture = Promise.resolve(src)
    .then((url) => rasterize(url, quarters))
    .then((made) => {
      if (gen !== latestCopy) throw new Error("stale");
      return made;
    });
  return writeClipboardImage(picture).then(
    () => gen === latestCopy,
    (err) => {
      if (gen !== latestCopy) return false;
      throw err;
    },
  );
}
