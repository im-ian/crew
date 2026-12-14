import { useCallback, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { createPortal } from "react-dom";
import {
  blank,
  COLORS,
  commit,
  pictureAt,
  placePicture,
  redo,
  removeItem,
  render,
  replaceItem,
  touched,
  undo,
  WIDTHS,
  type History,
  type Item,
  type Picture,
  type Tool,
} from "../drawModel";
import {
  ArrowUpRight,
  Circle,
  Eraser,
  Highlighter,
  Minus,
  MousePointer2,
  Pencil,
  Redo2,
  Square,
  Trash2,
  Undo2,
  X,
} from "../icons";
import { useT } from "../LocaleContext";
import type { MessageKey } from "../locales";

const TOOLS: { id: Tool; key: string; label: MessageKey; icon: typeof Pencil }[] = [
  { id: "select", key: "v", label: "draw.tool.select", icon: MousePointer2 },
  { id: "pen", key: "p", label: "draw.tool.pen", icon: Pencil },
  { id: "highlighter", key: "h", label: "draw.tool.highlighter", icon: Highlighter },
  { id: "eraser", key: "e", label: "draw.tool.eraser", icon: Eraser },
  { id: "line", key: "l", label: "draw.tool.line", icon: Minus },
  { id: "arrow", key: "a", label: "draw.tool.arrow", icon: ArrowUpRight },
  { id: "rect", key: "r", label: "draw.tool.rect", icon: Square },
  { id: "ellipse", key: "o", label: "draw.tool.ellipse", icon: Circle },
];

const SIZE_LABELS: MessageKey[] = ["draw.size.thin", "draw.size.medium", "draw.size.thick"];
const COLOR_LABELS: Record<(typeof COLORS)[number]["id"], MessageKey> = {
  black: "draw.color.black",
  red: "draw.color.red",
  yellow: "draw.color.yellow",
  green: "draw.color.green",
  blue: "draw.color.blue",
  purple: "draw.color.purple",
};

/** The handle that resizes a picture, in screen pixels. */
const HANDLE = 14;
/** The largest side of the attached PNG. */
const EXPORT_MAX = 3200;

const mac = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);

function readAsDataUrl(file: Blob): Promise<string> {
  return new Promise((done, fail) => {
    const r = new FileReader();
    r.onload = () => done(String(r.result));
    r.onerror = () => fail(r.error);
    r.readAsDataURL(file);
  });
}

function loadImage(src: string): Promise<HTMLImageElement> {
  return new Promise((done, fail) => {
    const img = new Image();
    img.onload = () => done(img);
    img.onerror = () => fail(new Error("not a picture"));
    img.src = src;
  });
}

function stamp(d = new Date()): string {
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}`;
}

type Drag =
  | { kind: "ink"; item: Item }
  | { kind: "move"; pic: Picture; dx: number; dy: number; moved: Picture }
  | { kind: "resize"; pic: Picture; moved: Picture };

/**
 * The drawing pad: a white page to sketch on, with pictures pasted or dropped
 * onto it, attached to the message as a PNG. It holds no secret and sends
 * nothing itself: 첨부 hands the PNG to the composer, which uploads it like
 * any picture.
 */
export function DrawPad({ onCancel, onAttach }: { onCancel: () => void; onAttach: (file: File) => void | Promise<void> }) {
  const t = useT();
  const [history, setHistory] = useState<History>(blank);
  const [tool, setTool] = useState<Tool>("pen");
  const [color, setColor] = useState<string>(COLORS[0].value);
  const [highlight, setHighlight] = useState<string>(COLORS[2].value);
  const [size, setSize] = useState(1);
  const [selected, setSelected] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [dropping, setDropping] = useState(false);
  const canvas = useRef<HTMLCanvasElement>(null);
  const ink = useRef<HTMLCanvasElement | null>(null);
  const pictures = useRef(new Map<string, HTMLImageElement>());
  const drag = useRef<Drag | null>(null);
  const [, redraw] = useState(0);
  const page = history.now;

  const paint = useCallback(() => {
    const el = canvas.current;
    const ctx = el?.getContext("2d");
    if (!el || !ctx) return;
    const ratio = Math.min(window.devicePixelRatio || 1, 2);
    if (el.width !== page.w * ratio || el.height !== page.h * ratio) {
      el.width = page.w * ratio;
      el.height = page.h * ratio;
    }
    if (!ink.current) ink.current = document.createElement("canvas");
    ink.current.width = el.width;
    ink.current.height = el.height;
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    const d = drag.current;
    let items = page.items;
    if (d?.kind === "ink") items = [...items, d.item];
    else if (d) items = items.map((it) => (it.kind === "image" && it.id === d.pic.id ? d.moved : it));
    render(ctx, { ...page, items }, pictures.current, ink.current.getContext("2d"));
    const sel = items.find((it): it is Picture => it.kind === "image" && it.id === selected);
    if (sel && tool === "select") {
      const unit = page.w / (el.getBoundingClientRect().width || page.w);
      ctx.save();
      ctx.strokeStyle = "#0b84f3";
      ctx.lineWidth = 2 * unit;
      ctx.setLineDash([6 * unit, 4 * unit]);
      ctx.strokeRect(sel.x, sel.y, sel.w, sel.h);
      ctx.setLineDash([]);
      ctx.fillStyle = "#ffffff";
      const hs = HANDLE * unit;
      ctx.fillRect(sel.x + sel.w - hs / 2, sel.y + sel.h - hs / 2, hs, hs);
      ctx.strokeRect(sel.x + sel.w - hs / 2, sel.y + sel.h - hs / 2, hs, hs);
      ctx.restore();
    }
  }, [page, selected, tool]);

  useEffect(paint);

  const apply = useCallback((next: (h: History) => History) => setHistory((h) => next(h)), []);

  async function addPictures(files: File[]) {
    for (const file of files) {
      if (!file.type.startsWith("image/")) continue;
      try {
        const src = await readAsDataUrl(file);
        const img = await loadImage(src);
        const id = `pic-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
        pictures.current.set(id, img);
        setHistory((h) => {
          const at = placePicture(h.now, img.naturalWidth || img.width, img.naturalHeight || img.height);
          const pic: Picture = { kind: "image", id, src, x: at.x, y: at.y, w: at.w, h: at.h };
          return commit(h, { ...at.page, items: [...at.page.items, pic] });
        });
        setSelected(id);
        setTool("select");
      } catch {
        // Not a picture the webview can read: left out.
      }
    }
  }

  // Keys and paste go to the pad while it is open, not to the composer under
  // it. The listeners stay put for the pad's life and call the newest
  // handlers: one put back on every render could miss a key while another
  // listener's update renders the app between the two.
  const keys = useRef<{ key: (e: KeyboardEvent) => void; paste: (e: ClipboardEvent) => void } | null>(null);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => keys.current?.key(e);
    const onPaste = (e: ClipboardEvent) => keys.current?.paste(e);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("paste", onPaste, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("paste", onPaste, true);
    };
  }, []);
  {
    const onKey = (e: KeyboardEvent) => {
      if (e.isComposing) return;
      const mod = mac ? e.metaKey : e.ctrlKey;
      if (asking) {
        if (e.key === "Escape") {
          e.preventDefault();
          setAsking(false);
        }
        return;
      }
      if (mod && e.key.toLowerCase() === "z") {
        e.preventDefault();
        e.stopPropagation();
        apply(e.shiftKey ? redo : undo);
        setSelected(null);
        return;
      }
      if (mod && e.key.toLowerCase() === "y" && !mac) {
        e.preventDefault();
        apply(redo);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        close();
        return;
      }
      if ((e.key === "Backspace" || e.key === "Delete") && selected) {
        e.preventDefault();
        const id = selected;
        apply((h) => commit(h, removeItem(h.now, id)));
        setSelected(null);
        return;
      }
      if (mod || e.altKey) return;
      const hit = TOOLS.find((x) => x.key === e.key.toLowerCase());
      if (hit) {
        e.preventDefault();
        setTool(hit.id);
        return;
      }
      if (e.key === "1" || e.key === "2" || e.key === "3") setSize(Number(e.key) - 1);
    };
    const onPaste = (e: ClipboardEvent) => {
      const files = Array.from(e.clipboardData?.files ?? []).filter((f) => f.type.startsWith("image/"));
      e.preventDefault();
      e.stopPropagation();
      if (files.length) void addPictures(files);
    };
    keys.current = { key: onKey, paste: onPaste };
  }

  function close() {
    if (touched(history)) setAsking(true);
    else onCancel();
  }

  function point(e: ReactPointerEvent<HTMLCanvasElement>): [number, number] {
    const r = e.currentTarget.getBoundingClientRect();
    const sx = page.w / (r.width || page.w);
    const sy = page.h / (r.height || page.h);
    return [(e.clientX - r.left) * sx, (e.clientY - r.top) * sy];
  }

  function onDown(e: ReactPointerEvent<HTMLCanvasElement>) {
    if (e.button !== 0 && e.pointerType === "mouse") return;
    e.currentTarget.setPointerCapture?.(e.pointerId);
    const [x, y] = point(e);
    if (tool === "select") {
      const r = e.currentTarget.getBoundingClientRect();
      const unit = page.w / (r.width || page.w);
      const sel = page.items.find((it): it is Picture => it.kind === "image" && it.id === selected);
      const hs = HANDLE * unit;
      if (sel && Math.abs(x - (sel.x + sel.w)) <= hs && Math.abs(y - (sel.y + sel.h)) <= hs) {
        drag.current = { kind: "resize", pic: sel, moved: sel };
        return;
      }
      const hit = pictureAt(page.items, x, y);
      setSelected(hit?.id ?? null);
      if (hit) drag.current = { kind: "move", pic: hit, dx: x - hit.x, dy: y - hit.y, moved: hit };
      return;
    }
    setSelected(null);
    if (tool === "pen" || tool === "highlighter" || tool === "eraser") {
      drag.current = {
        kind: "ink",
        item: {
          kind: "stroke",
          tool,
          color: tool === "highlighter" ? highlight : color,
          width: WIDTHS[tool][size],
          points: [x, y],
        },
      };
    } else {
      drag.current = { kind: "ink", item: { kind: tool, color, width: WIDTHS.pen[size], x1: x, y1: y, x2: x, y2: y } };
    }
    redraw((n) => n + 1);
  }

  function onMove(e: ReactPointerEvent<HTMLCanvasElement>) {
    const d = drag.current;
    if (!d) return;
    const [x, y] = point(e);
    if (d.kind === "ink") {
      const it = d.item;
      if (it.kind === "stroke") it.points.push(x, y);
      else if (it.kind !== "image") {
        let x2 = x;
        let y2 = y;
        // Shift: a straight line keeps to 45°, a box is square.
        if (e.shiftKey) {
          const dx = x - it.x1;
          const dy = y - it.y1;
          if (it.kind === "rect" || it.kind === "ellipse") {
            const s = Math.max(Math.abs(dx), Math.abs(dy));
            x2 = it.x1 + Math.sign(dx || 1) * s;
            y2 = it.y1 + Math.sign(dy || 1) * s;
          } else {
            const a = Math.round(Math.atan2(dy, dx) / (Math.PI / 4)) * (Math.PI / 4);
            const len = Math.hypot(dx, dy);
            x2 = it.x1 + Math.cos(a) * len;
            y2 = it.y1 + Math.sin(a) * len;
          }
        }
        it.x2 = x2;
        it.y2 = y2;
      }
    } else if (d.kind === "move") {
      d.moved = { ...d.pic, x: Math.round(x - d.dx), y: Math.round(y - d.dy) };
    } else {
      // Keeps the picture's shape.
      const w = Math.max(24, x - d.pic.x);
      d.moved = { ...d.pic, w: Math.round(w), h: Math.round((w * d.pic.h) / d.pic.w) };
    }
    redraw((n) => n + 1);
  }

  function onUp() {
    const d = drag.current;
    drag.current = null;
    if (!d) return;
    if (d.kind === "ink") {
      const it = d.item;
      const empty = it.kind !== "stroke" && it.kind !== "image" && Math.hypot(it.x2 - it.x1, it.y2 - it.y1) < 2;
      if (!empty) apply((h) => commit(h, { ...h.now, items: [...h.now.items, it] }));
    } else if (d.moved !== d.pic) {
      const moved = d.moved;
      apply((h) => commit(h, replaceItem(h.now, moved.id, moved)));
    }
    redraw((n) => n + 1);
  }

  async function attach() {
    if (busy) return;
    setBusy(true);
    try {
      const scale = Math.min(2, EXPORT_MAX / Math.max(page.w, page.h));
      const out = document.createElement("canvas");
      out.width = Math.round(page.w * scale);
      out.height = Math.round(page.h * scale);
      const ctx = out.getContext("2d");
      const layer = document.createElement("canvas");
      layer.width = out.width;
      layer.height = out.height;
      if (ctx) {
        ctx.setTransform(scale, 0, 0, scale, 0, 0);
        render(ctx, page, pictures.current, layer.getContext("2d"));
      }
      const blob = await new Promise<Blob | null>((done) =>
        out.toBlob ? out.toBlob(done, "image/png") : done(null),
      );
      if (!blob) throw new Error("no png");
      await onAttach(new File([blob], `drawing-${stamp()}.png`, { type: "image/png" }));
    } finally {
      setBusy(false);
    }
  }

  const tip = (label: MessageKey, key: string) => `${t(label)} (${key.toUpperCase()})`;
  const undoKey = mac ? "⌘Z" : "Ctrl+Z";
  const redoKey = mac ? "⇧⌘Z" : "Ctrl+Y";
  const inkTool = tool === "pen" || tool === "highlighter" || tool === "eraser";
  const sizeOf = inkTool ? WIDTHS[tool] : WIDTHS.pen;
  const shownColor = tool === "highlighter" ? highlight : color;
  const pickColor = (v: string) => (tool === "highlighter" ? setHighlight(v) : setColor(v));

  return createPortal(
    <div
      className="draw-backdrop"
      onPointerDown={(e) => {
        if (e.target === e.currentTarget) close();
      }}
    >
      <div
        className={"draw-sheet" + (dropping ? " is-dropping" : "")}
        role="dialog"
        aria-modal="true"
        aria-label={t("draw.title")}
        onDragOver={(e) => {
          if (Array.from(e.dataTransfer.types).includes("Files")) {
            e.preventDefault();
            setDropping(true);
          }
        }}
        onDragLeave={(e) => {
          if (e.currentTarget === e.target) setDropping(false);
        }}
        onDrop={(e) => {
          e.preventDefault();
          e.stopPropagation();
          setDropping(false);
          void addPictures(Array.from(e.dataTransfer.files));
        }}
      >
        <div className="draw-bar">
          <div className="draw-group" role="toolbar" aria-label={t("draw.tools")}>
            {TOOLS.map(({ id, key, label, icon: Icon }) => (
              <button
                key={id}
                type="button"
                className={"draw-btn" + (tool === id ? " is-on" : "")}
                aria-pressed={tool === id}
                aria-label={t(label)}
                title={tip(label, key)}
                data-tool={id}
                onClick={() => setTool(id)}
              >
                <Icon size={17} />
              </button>
            ))}
          </div>
          <span className="draw-sep" aria-hidden="true" />
          <div className="draw-group" role="group" aria-label={t("draw.size")}>
            {sizeOf.map((_, i) => (
              <button
                key={i}
                type="button"
                className={"draw-btn draw-size" + (size === i ? " is-on" : "")}
                aria-pressed={size === i}
                aria-label={t(SIZE_LABELS[i])}
                title={`${t(SIZE_LABELS[i])} (${i + 1})`}
                disabled={tool === "select"}
                onClick={() => setSize(i)}
              >
                <span style={{ width: 4 + i * 4, height: 4 + i * 4 }} />
              </button>
            ))}
          </div>
          <span className="draw-sep" aria-hidden="true" />
          <div className="draw-group" role="group" aria-label={t("draw.colors")}>
            {COLORS.map((c) => (
              <button
                key={c.id}
                type="button"
                className={"draw-swatch" + (shownColor === c.value ? " is-on" : "")}
                aria-pressed={shownColor === c.value}
                aria-label={t(COLOR_LABELS[c.id])}
                title={t(COLOR_LABELS[c.id])}
                disabled={tool === "eraser" || tool === "select"}
                style={{ ["--swatch" as string]: c.value }}
                onClick={() => pickColor(c.value)}
              />
            ))}
          </div>
          <span className="draw-sep" aria-hidden="true" />
          <div className="draw-group">
            <button
              type="button"
              className="draw-btn"
              aria-label={t("draw.undo")}
              title={`${t("draw.undo")} (${undoKey})`}
              disabled={!history.past.length}
              onClick={() => {
                apply(undo);
                setSelected(null);
              }}
            >
              <Undo2 size={17} />
            </button>
            <button
              type="button"
              className="draw-btn"
              aria-label={t("draw.redo")}
              title={`${t("draw.redo")} (${redoKey})`}
              disabled={!history.future.length}
              onClick={() => apply(redo)}
            >
              <Redo2 size={17} />
            </button>
            <button
              type="button"
              className="draw-btn"
              aria-label={t("draw.clear")}
              title={t("draw.clear")}
              disabled={!page.items.length}
              onClick={() => {
                apply((h) => commit(h, { ...h.now, items: [] }));
                setSelected(null);
              }}
            >
              <Trash2 size={17} />
            </button>
          </div>
          <button type="button" className="draw-close" aria-label={t("common.close")} title={t("common.close")} onClick={close}>
            <X size={17} />
          </button>
        </div>
        <div className="draw-stage">
          <div className="draw-page" style={{ ["--pw" as string]: page.w, ["--ph" as string]: page.h }}>
            <canvas
              ref={canvas}
              className={"draw-canvas is-" + tool}
              aria-label={t("draw.canvas")}
              onPointerDown={onDown}
              onPointerMove={onMove}
              onPointerUp={onUp}
              onPointerCancel={onUp}
            />
            {!page.items.length && !drag.current ? <p className="draw-empty">{t("draw.empty")}</p> : null}
          </div>
        </div>
        <div className="draw-foot">
          <span className="draw-foot-hint">{t("draw.hint")}</span>
          <button type="button" className="ghost" onClick={close}>
            {t("common.cancel")}
          </button>
          <button type="button" className="primary" disabled={!page.items.length || busy} onClick={() => void attach()}>
            {t("draw.attach")}
          </button>
        </div>
        {asking ? (
          <div className="draw-ask" role="alertdialog" aria-label={t("draw.discard.title")}>
            <div className="draw-ask-box">
              <b>{t("draw.discard.title")}</b>
              <div className="draw-ask-acts">
                <button type="button" className="ghost" autoFocus onClick={() => setAsking(false)}>
                  {t("draw.discard.keep")}
                </button>
                <button type="button" className="danger" onClick={onCancel}>
                  {t("draw.discard.drop")}
                </button>
              </div>
            </div>
          </div>
        ) : null}
      </div>
    </div>,
    document.body,
  );
}
