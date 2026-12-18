/** A rectangle on a picture, in the picture's own pixels. */
export type PictureRegion = { x: number; y: number; w: number; h: number };

export type ImagePoint = { x: number; y: number };

type Box = { left: number; top: number; width: number; height: number };

/**
 * A screen point, in the picture's own pixels. The box is the picture's
 * border box as drawn, rotation included. Quarters is the preview's clockwise
 * turn. Null when the point misses the picture.
 */
export function clientToImagePx(
  box: Box,
  natural: { width: number; height: number },
  clientX: number,
  clientY: number,
  quarters: number,
): ImagePoint | null {
  if (box.width <= 0 || box.height <= 0 || natural.width <= 0 || natural.height <= 0) return null;
  const q = ((quarters % 4) + 4) % 4;
  const dx = clientX - (box.left + box.width / 2);
  const dy = clientY - (box.top + box.height / 2);
  const rad = (-q * Math.PI) / 2;
  const cos = Math.cos(rad);
  const sin = Math.sin(rad);
  const lx = dx * cos - dy * sin;
  const ly = dx * sin + dy * cos;
  const swap = q % 2 === 1;
  const dispW = swap ? box.height : box.width;
  const dispH = swap ? box.width : box.height;
  const u = (lx + dispW / 2) / dispW;
  const v = (ly + dispH / 2) / dispH;
  if (u < -0.001 || v < -0.001 || u > 1.001 || v > 1.001) return null;
  return {
    x: clamp(u, natural.width),
    y: clamp(v, natural.height),
  };
}

function clamp(unit: number, size: number): number {
  return Math.min(size, Math.max(0, unit * size));
}

/** The box a drag spans, even a tiny one, so the rubber band can follow. */
export function spanBox(a: ImagePoint, b: ImagePoint): PictureRegion {
  return {
    x: Math.round(Math.min(a.x, b.x)),
    y: Math.round(Math.min(a.y, b.y)),
    w: Math.round(Math.abs(a.x - b.x)),
    h: Math.round(Math.abs(a.y - b.y)),
  };
}

/** A drag that is too small to be a region. */
export function regionBox(a: ImagePoint, b: ImagePoint): PictureRegion | null {
  const box = spanBox(a, b);
  if (box.w < 2 || box.h < 2) return null;
  return box;
}

/** What the bot reads after the picture quote: size, each box, and the marked copy. */
export function regionNote(width: number, height: number, regions: PictureRegion[], marked: string): string {
  const lines = [`image ${Math.round(width)}x${Math.round(height)}`];
  regions.forEach((r, i) => {
    lines.push(`${i + 1}: x=${Math.round(r.x)} y=${Math.round(r.y)} w=${Math.round(r.w)} h=${Math.round(r.h)}`);
  });
  lines.push(`marked: ${marked.trim()}`);
  return lines.join("\n");
}

/** What regionNote wrote, read back: the picture's size, how many boxes, and the marked copy. */
export type RegionNote = {
  width: number;
  height: number;
  count: number;
  marked: string;
  /** The lines as sent, so an edit sends them again unchanged. */
  raw: string;
};

const NOTE_SIZE = /^image (\d+)x(\d+)$/;
const NOTE_BOX = /^\d+: x=-?\d+ y=-?\d+ w=\d+ h=\d+$/;

/**
 * The one place that reads regionNote's lines back. A body that starts with
 * exactly that shape gives the note and the words after it; anything else
 * (a person typing "image 3x4") is left alone.
 */
export function splitRegionNote(body: string): { note: RegionNote | null; body: string } {
  const end = body.indexOf("\n\n");
  const head = end < 0 ? body : body.slice(0, end);
  const lines = head.split("\n");
  const size = NOTE_SIZE.exec(lines[0] ?? "");
  const last = lines[lines.length - 1] ?? "";
  if (!size || lines.length < 3 || !last.startsWith("marked: ")) return { note: null, body };
  const boxes = lines.slice(1, -1);
  if (!boxes.every((l) => NOTE_BOX.test(l))) return { note: null, body };
  const marked = last.slice("marked: ".length).trim();
  if (!marked) return { note: null, body };
  return {
    note: { width: Number(size[1]), height: Number(size[2]), count: boxes.length, marked, raw: head },
    body: end < 0 ? "" : body.slice(end + 2),
  };
}

const MARK = "#3b82f6";

/** Blue boxes and a numbered circle on each top-right corner, in picture pixels. */
export function paintRegions(ctx: CanvasRenderingContext2D, regions: PictureRegion[], width: number, height: number): void {
  const stroke = Math.max(2, Math.round(Math.min(width, height) * 0.004));
  const radius = Math.max(14, Math.round(Math.min(width, height) * 0.02));
  ctx.lineWidth = stroke;
  ctx.lineJoin = "round";
  ctx.strokeStyle = MARK;
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.font = `700 ${Math.round(radius * 1.15)}px sans-serif`;
  for (let i = 0; i < regions.length; i++) {
    const r = regions[i];
    ctx.strokeStyle = MARK;
    ctx.strokeRect(r.x + stroke / 2, r.y + stroke / 2, Math.max(0, r.w - stroke), Math.max(0, r.h - stroke));
    ctx.fillStyle = MARK;
    ctx.beginPath();
    ctx.arc(r.x + r.w, r.y, radius, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = "#fff";
    ctx.fillText(String(i + 1), r.x + r.w, r.y);
  }
}

/** The picture with the numbered boxes drawn on it, as a PNG data URL. */
export function markedDataUrl(img: CanvasImageSource, regions: PictureRegion[], width: number, height: number): string {
  if (width <= 0 || height <= 0) throw new Error("empty");
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("no canvas");
  ctx.drawImage(img, 0, 0, width, height);
  paintRegions(ctx, regions, width, height);
  const url = canvas.toDataURL("image/png");
  if (!url.startsWith("data:image/")) throw new Error("png");
  return url;
}

/**
 * The marked PNG, read from the picture's own address.
 * The preview's image comes from another origin, so drawing that element
 * taints the canvas and `toDataURL` throws. The note would then stay unsent.
 * Bytes from `fetch` become a bitmap this page owns, and the canvas stays clean.
 */
export async function markedPng(
  src: string,
  regions: PictureRegion[],
  width: number,
  height: number,
): Promise<string> {
  const res = await fetch(src);
  if (!res.ok) throw new Error(String(res.status));
  const bitmap = await createImageBitmap(await res.blob());
  try {
    return markedDataUrl(bitmap, regions, width, height);
  } finally {
    bitmap.close();
  }
}
