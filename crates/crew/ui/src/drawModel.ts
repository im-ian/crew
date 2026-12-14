// The drawing pad's picture as data: a white page of a size, and what is on
// it, in the order it was put there. Pictures go under the ink, so the eraser
// takes off ink and leaves a pasted screenshot as it was. Every change is a
// new page, so undo and redo are steps through a list.

export type Tool = "select" | "pen" | "highlighter" | "eraser" | "line" | "arrow" | "rect" | "ellipse";

export type Stroke = {
  kind: "stroke";
  tool: "pen" | "highlighter" | "eraser";
  color: string;
  width: number;
  /** x, y, x, y… in page units. */
  points: number[];
};

export type Shape = {
  kind: "line" | "arrow" | "rect" | "ellipse";
  color: string;
  width: number;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
};

export type Picture = {
  kind: "image";
  id: string;
  /** A `data:` URL, so the page needs nothing outside itself. */
  src: string;
  x: number;
  y: number;
  w: number;
  h: number;
};

export type Item = Stroke | Shape | Picture;

export type Page = { w: number; h: number; items: Item[] };

export type History = { past: Page[]; now: Page; future: Page[] };

export const PAGE_W = 1200;
export const PAGE_H = 800;
/** The longest side a page takes on from a picture. */
const PAGE_MAX = 1800;
const PAGE_MIN = 480;

export function blank(): History {
  return { past: [], now: { w: PAGE_W, h: PAGE_H, items: [] }, future: [] };
}

export function commit(h: History, next: Page): History {
  return { past: [...h.past, h.now], now: next, future: [] };
}

export function undo(h: History): History {
  const prev = h.past[h.past.length - 1];
  return prev ? { past: h.past.slice(0, -1), now: prev, future: [h.now, ...h.future] } : h;
}

export function redo(h: History): History {
  const [next, ...rest] = h.future;
  return next ? { past: [...h.past, h.now], now: next, future: rest } : h;
}

/** Anything to lose: drawn on, or changed and not all undone. */
export function touched(h: History): boolean {
  return h.now.items.length > 0;
}

/** Widths per tool, thin to thick. */
export const WIDTHS: Record<"pen" | "highlighter" | "eraser", [number, number, number]> = {
  pen: [2, 4, 8],
  highlighter: [12, 20, 32],
  eraser: [12, 28, 56],
};

export const COLORS = [
  { id: "black", value: "#1f2328" },
  { id: "red", value: "#e5484d" },
  { id: "yellow", value: "#f5c400" },
  { id: "green", value: "#30a46c" },
  { id: "blue", value: "#0b84f3" },
  { id: "purple", value: "#8e4ec6" },
] as const;

/**
 * Where a pasted picture of `iw`×`ih` goes. On an empty page the page takes
 * the picture's shape (within limits), so a screenshot fills it; otherwise
 * the picture is made to fit inside the page, centered, never enlarged.
 */
export function placePicture(page: Page, iw: number, ih: number): { page: Page; x: number; y: number; w: number; h: number } {
  let { w, h } = page;
  if (!page.items.length && iw > 0 && ih > 0) {
    const long = Math.max(iw, ih);
    const scale = long > PAGE_MAX ? PAGE_MAX / long : long < PAGE_MIN ? PAGE_MIN / long : 1;
    w = Math.round(iw * scale);
    h = Math.round(ih * scale);
    return { page: { ...page, w, h }, x: 0, y: 0, w, h };
  }
  const fit = Math.min(1, (w * 0.9) / iw, (h * 0.9) / ih);
  const pw = Math.round(iw * fit);
  const ph = Math.round(ih * fit);
  return { page, x: Math.round((w - pw) / 2), y: Math.round((h - ph) / 2), w: pw, h: ph };
}

/** The top picture under the point, if any. */
export function pictureAt(items: Item[], x: number, y: number): Picture | null {
  for (let i = items.length - 1; i >= 0; i--) {
    const it = items[i];
    if (it.kind === "image" && x >= it.x && x <= it.x + it.w && y >= it.y && y <= it.y + it.h) return it;
  }
  return null;
}

export function replaceItem(page: Page, id: string, next: Picture): Page {
  return { ...page, items: page.items.map((it) => (it.kind === "image" && it.id === id ? next : it)) };
}

export function removeItem(page: Page, id: string): Page {
  return { ...page, items: page.items.filter((it) => !(it.kind === "image" && it.id === id)) };
}

/** Draws the page: white, the pictures, then the ink on a layer of its own. */
export function render(
  ctx: CanvasRenderingContext2D,
  page: Page,
  pictures: Map<string, CanvasImageSource>,
  ink?: CanvasRenderingContext2D | null,
) {
  ctx.save();
  ctx.fillStyle = "#ffffff";
  ctx.fillRect(0, 0, page.w, page.h);
  for (const it of page.items) {
    if (it.kind !== "image") continue;
    const img = pictures.get(it.id);
    if (img) ctx.drawImage(img, it.x, it.y, it.w, it.h);
  }
  // The eraser cuts through ink only: ink is drawn apart, then laid on top.
  const layer = ink ?? ctx;
  if (ink) {
    ink.save();
    ink.setTransform(ctx.getTransform());
    ink.clearRect(0, 0, page.w, page.h);
  }
  for (const it of page.items) {
    if (it.kind === "image") continue;
    drawInk(layer, it);
  }
  if (ink) {
    ink.restore();
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.drawImage(ink.canvas, 0, 0);
  }
  ctx.restore();
}

function drawInk(ctx: CanvasRenderingContext2D, it: Stroke | Shape) {
  ctx.save();
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  ctx.lineWidth = it.width;
  ctx.strokeStyle = it.color;
  if (it.kind === "stroke") {
    if (it.tool === "eraser") {
      ctx.globalCompositeOperation = "destination-out";
      ctx.strokeStyle = "#000";
    } else if (it.tool === "highlighter") {
      ctx.globalAlpha = 0.38;
      ctx.lineCap = "square";
    }
    strokePath(ctx, it.points);
  } else if (it.kind === "rect") {
    ctx.strokeRect(Math.min(it.x1, it.x2), Math.min(it.y1, it.y2), Math.abs(it.x2 - it.x1), Math.abs(it.y2 - it.y1));
  } else if (it.kind === "ellipse") {
    ctx.beginPath();
    ctx.ellipse((it.x1 + it.x2) / 2, (it.y1 + it.y2) / 2, Math.abs(it.x2 - it.x1) / 2, Math.abs(it.y2 - it.y1) / 2, 0, 0, Math.PI * 2);
    ctx.stroke();
  } else {
    ctx.beginPath();
    ctx.moveTo(it.x1, it.y1);
    ctx.lineTo(it.x2, it.y2);
    ctx.stroke();
    if (it.kind === "arrow") {
      const [a, b] = arrowHead(it);
      ctx.beginPath();
      ctx.moveTo(a[0], a[1]);
      ctx.lineTo(it.x2, it.y2);
      ctx.lineTo(b[0], b[1]);
      ctx.stroke();
    }
  }
  ctx.restore();
}

/** The two ends of an arrow's head, scaled with its line. */
export function arrowHead(s: Pick<Shape, "x1" | "y1" | "x2" | "y2" | "width">): [[number, number], [number, number]] {
  const angle = Math.atan2(s.y2 - s.y1, s.x2 - s.x1);
  const len = Math.max(12, s.width * 4);
  const spread = Math.PI / 7;
  return [
    [s.x2 - len * Math.cos(angle - spread), s.y2 - len * Math.sin(angle - spread)],
    [s.x2 - len * Math.cos(angle + spread), s.y2 - len * Math.sin(angle + spread)],
  ];
}

/** A smooth line through the points: curves between their midpoints. */
function strokePath(ctx: CanvasRenderingContext2D, p: number[]) {
  if (p.length < 2) return;
  ctx.beginPath();
  ctx.moveTo(p[0], p[1]);
  if (p.length === 2) {
    // A tap: a dot.
    ctx.lineTo(p[0] + 0.01, p[1]);
  } else {
    for (let i = 2; i < p.length - 2; i += 2) {
      const mx = (p[i] + p[i + 2]) / 2;
      const my = (p[i + 1] + p[i + 3]) / 2;
      ctx.quadraticCurveTo(p[i], p[i + 1], mx, my);
    }
    ctx.lineTo(p[p.length - 2], p[p.length - 1]);
  }
  ctx.stroke();
}
