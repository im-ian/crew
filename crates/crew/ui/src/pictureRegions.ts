import { api } from "./api";

/** A rectangle on a picture, in the picture's own pixels. */
export type PictureRegion = {
  x: number;
  y: number;
  w: number;
  h: number;
  /** Words about this box. Empty, or left out, is a mark with no note. */
  text?: string;
  /** The number written on the box. Left out, the boxes are numbered from 1. */
  n?: number;
};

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

/** Boxes drawn on a picture, and what it takes to save a copy with them on. */
export type PictureMarks = {
  /** The address the picture was read from. */
  src: string;
  width: number;
  height: number;
  regions: PictureRegion[];
};

/**
 * What the bot reads after the picture quote.
 *
 * ```text
 * image WxH
 * N: x= y= w= h=
 * ```
 * words, which may be several lines
 * ```
 * marked: path
 * ```
 *
 * A box with no words has no fence. The fence is longer than any run of
 * backticks in the words, so a blank line, or a line that starts with
 * `marked:`, stays part of the words. N is that box's own number, which
 * need not start at 1. An old note, with no fences, is the same shape.
 */
export function regionNote(width: number, height: number, regions: PictureRegion[], marked: string): string {
  const lines = [`image ${Math.round(width)}x${Math.round(height)}`];
  regions.forEach((r, i) => {
    const n = r.n ?? i + 1;
    lines.push(`${n}: x=${Math.round(r.x)} y=${Math.round(r.y)} w=${Math.round(r.w)} h=${Math.round(r.h)}`);
    const text = (r.text ?? "").replace(/\r\n/g, "\n").trim();
    if (text) lines.push(noteFence(text));
  });
  lines.push(`marked: ${marked.trim()}`);
  return lines.join("\n");
}

/** A fence longer than any backtick run in `text`, so the words can quote code. */
function noteFence(text: string): string {
  let n = 3;
  for (const run of text.match(/`+/g) ?? []) n = Math.max(n, run.length + 1);
  const bar = "`".repeat(n);
  return `${bar}\n${text}\n${bar}`;
}

/** Saves the copy with the boxes on, and gives the lines that go with it. */
export async function saveMarks(marks: PictureMarks): Promise<string> {
  const { src, width, height, regions } = marks;
  const path = await api.saveUpload("regions.png", await markedPng(src, regions, width, height));
  if (!path) throw new Error("save");
  return regionNote(width, height, regions, path);
}

/** One box as regionNote wrote it, words included. */
export type RegionBox = {
  n: number;
  x: number;
  y: number;
  w: number;
  h: number;
  /** Empty when the box was only a mark. */
  text: string;
};

/** What regionNote wrote, read back: the picture's size, each box, and the marked copy. */
export type RegionNote = {
  width: number;
  height: number;
  count: number;
  boxes: RegionBox[];
  marked: string;
  /** The lines as sent, so an edit sends them again unchanged. */
  raw: string;
};

const NOTE_SIZE = /^image (\d+)x(\d+)$/;
const NOTE_BOX = /^(\d+): x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)$/;
const NOTE_FENCE = /^(`{3,})$/;

/**
 * The one place that reads regionNote's lines back. A body that starts with
 * exactly that shape gives the note and the words after it; anything else
 * (a person typing "image 3x4") is left alone. Words live in a fence, so a
 * blank line in them is not the end of the note.
 */
export function splitRegionNote(body: string): { note: RegionNote | null; body: string } {
  const lines = body.split("\n");
  const size = NOTE_SIZE.exec(lines[0] ?? "");
  if (!size) return { note: null, body };
  const boxes: RegionBox[] = [];
  let i = 1;
  while (i < lines.length) {
    const box = NOTE_BOX.exec(lines[i] ?? "");
    if (box) {
      i += 1;
      let text = "";
      const open = NOTE_FENCE.exec(lines[i] ?? "");
      if (open) {
        const bar = open[1];
        const start = i + 1;
        let closed = -1;
        for (let j = start; j < lines.length; j++) {
          if (lines[j] === bar) {
            closed = j;
            break;
          }
        }
        if (closed < 0) return { note: null, body };
        text = lines.slice(start, closed).join("\n");
        i = closed + 1;
      }
      boxes.push({
        n: Number(box[1]),
        x: Number(box[2]),
        y: Number(box[3]),
        w: Number(box[4]),
        h: Number(box[5]),
        text,
      });
      continue;
    }
    const line = lines[i] ?? "";
    if (boxes.length > 0 && line.startsWith("marked: ")) {
      const marked = line.slice("marked: ".length).trim();
      if (!marked) return { note: null, body };
      const rest = lines.slice(i + 1);
      if (rest.length > 0 && rest[0] !== "") return { note: null, body };
      const raw = lines.slice(0, i + 1).join("\n");
      return {
        note: {
          width: Number(size[1]),
          height: Number(size[2]),
          count: boxes.length,
          boxes,
          marked,
          raw,
        },
        body: rest.slice(1).join("\n"),
      };
    }
    return { note: null, body };
  }
  return { note: null, body };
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
  // The smaller box is painted last, so it sits on top where two overlap.
  const order = regions.map((r, i) => ({ r, n: r.n ?? i + 1 }));
  order.sort((a, b) => b.r.w * b.r.h - a.r.w * a.r.h);
  for (const { r, n } of order) {
    ctx.strokeStyle = MARK;
    ctx.strokeRect(r.x + stroke / 2, r.y + stroke / 2, Math.max(0, r.w - stroke), Math.max(0, r.h - stroke));
    ctx.fillStyle = MARK;
    ctx.beginPath();
    ctx.arc(r.x + r.w, r.y, radius, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = "#fff";
    ctx.fillText(String(n), r.x + r.w, r.y);
  }
}

/** iOS draws nothing on a canvas with more pixels than this. */
const CANVAS_MAX = 16_777_216;

/**
 * The picture with the numbered boxes drawn on it, as a PNG data URL. Only
 * this copy of a very large photo is smaller: the note's numbers stay in the
 * picture's own pixels.
 */
export function markedDataUrl(img: CanvasImageSource, regions: PictureRegion[], width: number, height: number): string {
  if (width <= 0 || height <= 0) throw new Error("empty");
  const shrink = Math.min(1, Math.sqrt(CANVAS_MAX / (width * height)));
  const w = Math.floor(width * shrink);
  const h = Math.floor(height * shrink);
  const canvas = document.createElement("canvas");
  canvas.width = w;
  canvas.height = h;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("no canvas");
  ctx.drawImage(img, 0, 0, w, h);
  const boxes = regions.map((r) => ({ x: r.x * shrink, y: r.y * shrink, w: r.w * shrink, h: r.h * shrink }));
  paintRegions(ctx, boxes, w, h);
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
  const blob = await res.blob();
  const bitmap = await createImageBitmap(blob).catch(() => null);
  if (!bitmap) return markedFromImage(blob, regions, width, height);
  try {
    return markedDataUrl(bitmap, regions, width, height);
  } finally {
    bitmap.close();
  }
}

/** The same for a picture no bitmap is made of: an SVG only opens as an image. */
async function markedFromImage(blob: Blob, regions: PictureRegion[], width: number, height: number): Promise<string> {
  const src = URL.createObjectURL(blob);
  try {
    const img = new Image();
    await new Promise<void>((ok, no) => {
      img.onload = () => ok();
      img.onerror = () => no(new Error("decode"));
      img.src = src;
    });
    return markedDataUrl(img, regions, width, height);
  } finally {
    URL.revokeObjectURL(src);
  }
}

export type ScreenRect = { left: number; top: number; right: number; bottom: number };

/** Where the note sits beside its box: the first side that has the room. */
export type PopPlace = { side: "right" | "left" | "below" | "above"; left: number; top: number };

/**
 * The note opens to the right of the box, then the left, then below, then
 * above. A phone has no side room: the note is as wide as the screen, so it
 * opens below, or above when that would sit under the keyboard.
 * Coordinates are the screen's, the same space as getBoundingClientRect.
 */
export function placeRegionPop(opts: {
  box: ScreenRect;
  view: ScreenRect;
  pop: { width: number; height: number };
  phone: boolean;
  screenRight: number;
  /** Top of the keyboard. A desktop passes a number past the view. */
  limitBottom: number;
}): PopPlace {
  const { box: b, view, pop, phone } = opts;
  const w = pop.width;
  const h = pop.height;
  const g = 10;
  const L = phone ? 8 : view.left;
  const R = phone ? opts.screenRight - 8 : view.right;
  const T = view.top;
  const B = phone ? Number.POSITIVE_INFINITY : view.bottom;
  const cl = (v: number, a: number, z: number) => Math.max(a, Math.min(v, z));
  if (!phone && b.right + g + 12 + w <= R) {
    return { side: "right", left: b.right + g + 4, top: cl(b.top, T, B - h) };
  }
  if (!phone && b.left - g - w >= L) {
    return { side: "left", left: b.left - g - w, top: cl(b.top, T, B - h) };
  }
  const belowFits = phone ? b.bottom + g + h < opts.limitBottom : b.bottom + g + h <= B;
  if (belowFits) {
    return { side: "below", left: cl(b.left, L, R - w), top: b.bottom + g };
  }
  return { side: "above", left: cl(b.left, L, R - w), top: b.top - g - h - (phone ? 6 : 2) };
}

/**
 * How far to push the picture up so the box and its note stay above the
 * keyboard. Zero when they already do.
 */
export function regionLift(boxBottom: number, popHeight: number, limitBottom: number): number {
  const need = boxBottom + (popHeight > 0 ? popHeight + 10 : 10) + 8 - limitBottom;
  return need > 0 ? need : 0;
}
