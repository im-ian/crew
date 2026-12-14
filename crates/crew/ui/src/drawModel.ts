// The drawing pad's picture as data: a white page of a size, and what is on
// it, in the order it was put there. Pictures go under the ink, so the eraser
// takes off ink and leaves a pasted screenshot as it was. Every change is a
// new page, so undo and redo are steps through a list. Every item has an id,
// so the select tool can pick, move and remove any of them.

export type Tool = "select" | "pen" | "highlighter" | "eraser" | "line" | "arrow" | "rect" | "ellipse" | "text";

export type Stroke = {
  kind: "stroke";
  id: string;
  tool: "pen" | "highlighter" | "eraser";
  color: string;
  width: number;
  /** x, y, x, y… in page units. */
  points: number[];
};

export type Shape = {
  kind: "line" | "arrow" | "rect" | "ellipse";
  id: string;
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

/** Typed words: lines from the top-left corner, measured when placed. */
export type Text = {
  kind: "text";
  id: string;
  text: string;
  color: string;
  /** Font size in page units. */
  size: number;
  x: number;
  y: number;
  w: number;
  h: number;
};

export type Item = Stroke | Shape | Picture | Text;

export type Box = { x: number; y: number; w: number; h: number };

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

/** Font sizes for the text tool, small to large. */
export const TEXT_SIZES: [number, number, number] = [20, 32, 48];
export const LINE_HEIGHT = 1.25;
export const FONT = '-apple-system, BlinkMacSystemFont, "Apple SD Gothic Neo", "Segoe UI", sans-serif';

let seq = 0;
export function uid(prefix = "it"): string {
  seq += 1;
  return `${prefix}-${Date.now().toString(36)}-${seq}`;
}

let measurer: CanvasRenderingContext2D | null | undefined;
/** The box typed words take, measured with the page's font. */
export function measureText(text: string, size: number): { w: number; h: number } {
  const lines = text.split("\n");
  if (measurer === undefined) {
    try {
      measurer = typeof document !== "undefined" ? document.createElement("canvas").getContext("2d") : null;
    } catch {
      measurer = null;
    }
  }
  let w = 0;
  for (const line of lines) {
    let lw: number | undefined;
    if (measurer) {
      measurer.font = `${size}px ${FONT}`;
      lw = measurer.measureText?.(line)?.width;
    }
    // No canvas to measure with (tests): about half an em a letter, a full one for Hangul.
    if (typeof lw !== "number") lw = [...line].reduce((n, ch) => n + (/[\u1100-\uffdc]/.test(ch) ? 1 : 0.6), 0) * size;
    w = Math.max(w, lw);
  }
  return { w: Math.ceil(Math.max(w, size * 0.5)), h: Math.ceil(lines.length * size * LINE_HEIGHT) };
}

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

/** The box an item covers, its line width included. */
export function bounds(it: Item): Box {
  if (it.kind === "image" || it.kind === "text") return { x: it.x, y: it.y, w: it.w, h: it.h };
  const pad = it.width / 2;
  let xs: number[];
  let ys: number[];
  if (it.kind === "stroke") {
    xs = it.points.filter((_, i) => i % 2 === 0);
    ys = it.points.filter((_, i) => i % 2 === 1);
  } else {
    xs = [it.x1, it.x2];
    ys = [it.y1, it.y2];
  }
  const x = Math.min(...xs) - pad;
  const y = Math.min(...ys) - pad;
  return { x, y, w: Math.max(...xs) + pad - x, h: Math.max(...ys) + pad - y };
}

function nearSegment(px: number, py: number, ax: number, ay: number, bx: number, by: number): number {
  const dx = bx - ax;
  const dy = by - ay;
  const len = dx * dx + dy * dy;
  const t = len ? Math.max(0, Math.min(1, ((px - ax) * dx + (py - ay) * dy) / len)) : 0;
  return Math.hypot(px - (ax + t * dx), py - (ay + t * dy));
}

/**
 * The top item under the point, `slop` page units around a line counting as
 * on it. A line is hit along its length, a box, a ring, words or a picture
 * anywhere inside. Eraser marks are not things to pick.
 */
export function itemAt(items: Item[], x: number, y: number, slop = 6): Item | null {
  for (let i = items.length - 1; i >= 0; i--) {
    const it = items[i];
    if (it.kind === "stroke") {
      if (it.tool === "eraser") continue;
      const p = it.points;
      const reach = it.width / 2 + slop;
      if (p.length === 2 && Math.hypot(x - p[0], y - p[1]) <= reach) return it;
      for (let j = 0; j + 3 < p.length; j += 2) if (nearSegment(x, y, p[j], p[j + 1], p[j + 2], p[j + 3]) <= reach) return it;
    } else if (it.kind === "line" || it.kind === "arrow") {
      if (nearSegment(x, y, it.x1, it.y1, it.x2, it.y2) <= it.width / 2 + slop) return it;
    } else {
      const b = bounds(it);
      if (x >= b.x - slop && x <= b.x + b.w + slop && y >= b.y - slop && y <= b.y + b.h + slop) return it;
    }
  }
  return null;
}

/** The item moved by dx, dy. */
export function moveItem<T extends Item>(it: T, dx: number, dy: number): T {
  if (it.kind === "stroke") return { ...it, points: it.points.map((v, i) => v + (i % 2 === 0 ? dx : dy)) };
  if (it.kind === "image" || it.kind === "text") return { ...it, x: it.x + dx, y: it.y + dy };
  const s = it as Shape;
  return { ...s, x1: s.x1 + dx, y1: s.y1 + dy, x2: s.x2 + dx, y2: s.y2 + dy } as T;
}

/** Whether an item has a corner to resize it by: pictures and words. */
export function resizable(it: Item): it is Picture | Text {
  return it.kind === "image" || it.kind === "text";
}

/** A picture or words made `w` wide, keeping their shape. */
export function resizeTo(it: Picture | Text, w: number): Picture | Text {
  const nw = Math.max(24, w);
  if (it.kind === "image") return { ...it, w: Math.round(nw), h: Math.round((nw * it.h) / it.w) };
  const size = Math.max(8, Math.round((it.size * nw) / it.w));
  return { ...it, size, ...measureText(it.text, size) };
}

export function replaceItem(page: Page, next: Item): Page {
  return { ...page, items: page.items.map((it) => (it.id === next.id ? next : it)) };
}

export function removeItem(page: Page, id: string): Page {
  return { ...page, items: page.items.filter((it) => it.id !== id) };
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

function drawInk(ctx: CanvasRenderingContext2D, it: Stroke | Shape | Text) {
  ctx.save();
  if (it.kind === "text") {
    ctx.fillStyle = it.color;
    ctx.font = `${it.size}px ${FONT}`;
    ctx.textBaseline = "top";
    // Half the leading above each line, as the box it was typed in sets it.
    const lead = ((LINE_HEIGHT - 1) * it.size) / 2;
    it.text.split("\n").forEach((line, i) => ctx.fillText(line, it.x, it.y + lead + i * it.size * LINE_HEIGHT));
    ctx.restore();
    return;
  }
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
