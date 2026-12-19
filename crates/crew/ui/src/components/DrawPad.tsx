import { useCallback, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { createPortal } from "react-dom";
import { Modal } from "./Modal";
import {
  blank,
  bounds,
  COLORS,
  commit,
  FONT,
  itemAt,
  LINE_HEIGHT,
  measureText,
  moveItem,
  placePicture,
  redo,
  removeItem,
  render,
  replaceItem,
  resizable,
  resizeTo,
  TEXT_SIZES,
  touched,
  uid,
  undo,
  WIDTHS,
  type History,
  type Item,
  type Picture,
  type Text,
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
  Type,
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
  { id: "text", key: "t", label: "draw.tool.text", icon: Type },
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

/** The handle that resizes a picture or words, in screen pixels. */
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
  | { kind: "move"; item: Item; x: number; y: number; moved: Item }
  | { kind: "resize"; item: Picture | Text; moved: Item };

/** Words being typed: new ones (no id) or ones on the page being changed. */
type Editing = { id: string | null; x: number; y: number; text: string; color: string; size: number };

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
  const [editing, setEditing] = useState<Editing | null>(null);
  const editingRef = useRef<Editing | null>(null);
  editingRef.current = editing;
  const textBox = useRef<HTMLTextAreaElement>(null);
  const [scale, setScale] = useState(1);
  const canvas = useRef<HTMLCanvasElement>(null);
  const ink = useRef<HTMLCanvasElement | null>(null);
  const pictures = useRef(new Map<string, HTMLImageElement>());
  const drag = useRef<Drag | null>(null);
  // The finger or pen that began the stroke: another touching down meanwhile
  // is not a new stroke, and its lifting does not end this one.
  const dragPointer = useRef<number | null>(null);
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
    else if (d) items = items.map((it) => (it.id === d.item.id ? d.moved : it));
    // Words being changed show in their box, not twice.
    if (editing?.id) items = items.filter((it) => it.id !== editing.id);
    render(ctx, { ...page, items }, pictures.current, ink.current.getContext("2d"));
    const sel = items.find((it) => it.id === selected);
    if (sel && tool === "select") {
      const unit = page.w / (el.getBoundingClientRect().width || page.w);
      const b = bounds(sel);
      const pad = 4 * unit;
      ctx.save();
      ctx.strokeStyle = "#0b84f3";
      ctx.lineWidth = 2 * unit;
      ctx.setLineDash([6 * unit, 4 * unit]);
      ctx.strokeRect(b.x - pad, b.y - pad, b.w + pad * 2, b.h + pad * 2);
      ctx.setLineDash([]);
      if (resizable(sel)) {
        ctx.fillStyle = "#ffffff";
        const hs = HANDLE * unit;
        ctx.fillRect(b.x + b.w - hs / 2, b.y + b.h - hs / 2, hs, hs);
        ctx.strokeRect(b.x + b.w - hs / 2, b.y + b.h - hs / 2, hs, hs);
      }
      ctx.restore();
    }
  }, [page, selected, tool, editing]);

  useEffect(paint);

  const apply = useCallback((next: (h: History) => History) => setHistory((h) => next(h)), []);

  async function addPictures(files: File[]) {
    for (const file of files) {
      if (!file.type.startsWith("image/")) continue;
      try {
        const src = await readAsDataUrl(file);
        const img = await loadImage(src);
        const id = uid("pic");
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
      // The box being typed in keeps its own keys.
      if (e.isComposing || editingRef.current) return;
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
      // By the letter typed; a Korean layout types no Latin letter, so then by the key's place.
      const place = /^Key([A-Z])$/.exec(e.code)?.[1]?.toLowerCase();
      const hit = TOOLS.find((x) => x.key === e.key.toLowerCase()) ?? TOOLS.find((x) => x.key === place);
      if (hit) {
        e.preventDefault();
        setTool(hit.id);
        return;
      }
      if (e.key === "1" || e.key === "2" || e.key === "3") setSize(Number(e.key) - 1);
    };
    const onPaste = (e: ClipboardEvent) => {
      const files = Array.from(e.clipboardData?.files ?? []).filter((f) => f.type.startsWith("image/"));
      // Words pasted into the box being typed in stay words.
      if (editingRef.current && !files.length) return;
      e.preventDefault();
      e.stopPropagation();
      if (files.length) void addPictures(files);
    };
    keys.current = { key: onKey, paste: onPaste };
  }

  function startEditing(next: Editing, at: HTMLCanvasElement) {
    setScale((at.getBoundingClientRect().width || page.w) / page.w);
    setSelected(next.id);
    setEditing(next);
  }

  /** Puts the typed words on the page (or takes them off, emptied). */
  function finishEditing() {
    const ed = editingRef.current;
    if (!ed) return;
    editingRef.current = null;
    setEditing(null);
    const text = ed.text.replace(/\s+$/, "");
    if (!text) {
      if (ed.id) {
        const id = ed.id;
        apply((h) => commit(h, removeItem(h.now, id)));
      }
      setSelected(null);
      return;
    }
    const item: Text = { kind: "text", id: ed.id ?? uid("text"), text, color: ed.color, size: ed.size, x: ed.x, y: ed.y, ...measureText(text, ed.size) };
    apply((h) => commit(h, ed.id ? replaceItem(h.now, item) : { ...h.now, items: [...h.now.items, item] }));
    setSelected(item.id);
  }

  function cancelEditing() {
    editingRef.current = null;
    setEditing(null);
  }

  useEffect(() => {
    if (!editing) return;
    const el = textBox.current;
    if (el && document.activeElement !== el) {
      el.focus();
      el.setSelectionRange(el.value.length, el.value.length);
    }
  }, [editing]);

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
    if (drag.current && dragPointer.current !== e.pointerId) return;
    dragPointer.current = e.pointerId;
    e.currentTarget.setPointerCapture?.(e.pointerId);
    const [x, y] = point(e);
    // A click away from the words being typed puts them down, and does no more.
    if (editingRef.current) {
      e.preventDefault();
      finishEditing();
      return;
    }
    const r = e.currentTarget.getBoundingClientRect();
    const unit = page.w / (r.width || page.w);
    if (tool === "select") {
      const sel = page.items.find((it) => it.id === selected);
      const hs = HANDLE * unit;
      if (sel && resizable(sel)) {
        const b = bounds(sel);
        if (Math.abs(x - (b.x + b.w)) <= hs && Math.abs(y - (b.y + b.h)) <= hs) {
          drag.current = { kind: "resize", item: sel, moved: sel };
          return;
        }
      }
      const hit = itemAt(page.items, x, y, 6 * unit);
      setSelected(hit?.id ?? null);
      if (hit) drag.current = { kind: "move", item: hit, x, y, moved: hit };
      redraw((n) => n + 1);
      return;
    }
    if (tool === "text") {
      // On words: change them. Elsewhere: new words where the click was.
      e.preventDefault();
      const hit = itemAt(page.items, x, y, 4 * unit);
      if (hit?.kind === "text") startEditing({ id: hit.id, x: hit.x, y: hit.y, text: hit.text, color: hit.color, size: hit.size }, e.currentTarget);
      else startEditing({ id: null, x, y: y - (TEXT_SIZES[size] * LINE_HEIGHT) / 2, text: "", color, size: TEXT_SIZES[size] }, e.currentTarget);
      return;
    }
    setSelected(null);
    if (tool === "pen" || tool === "highlighter" || tool === "eraser") {
      drag.current = {
        kind: "ink",
        item: {
          kind: "stroke",
          id: uid("ink"),
          tool,
          color: tool === "highlighter" ? highlight : color,
          width: WIDTHS[tool][size],
          points: [x, y],
        },
      };
    } else {
      drag.current = { kind: "ink", item: { kind: tool, id: uid("ink"), color, width: WIDTHS.pen[size], x1: x, y1: y, x2: x, y2: y } };
    }
    redraw((n) => n + 1);
  }

  function onMove(e: ReactPointerEvent<HTMLCanvasElement>) {
    const d = drag.current;
    if (!d || e.pointerId !== dragPointer.current) return;
    const [x, y] = point(e);
    if (d.kind === "ink") {
      const it = d.item;
      if (it.kind === "stroke") it.points.push(x, y);
      else if (it.kind !== "image" && it.kind !== "text") {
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
      d.moved = moveItem(d.item, Math.round(x - d.x), Math.round(y - d.y));
    } else {
      // Keeps the shape: a picture's sides, or words' size.
      d.moved = resizeTo(d.item, x - d.item.x);
    }
    redraw((n) => n + 1);
  }

  function onUp(e: ReactPointerEvent<HTMLCanvasElement>) {
    if (drag.current && e.pointerId !== dragPointer.current) return;
    const d = drag.current;
    drag.current = null;
    if (!d) return;
    if (d.kind === "ink") {
      const it = d.item;
      const empty =
        it.kind !== "stroke" && it.kind !== "image" && it.kind !== "text" && Math.hypot(it.x2 - it.x1, it.y2 - it.y1) < 2;
      if (!empty) apply((h) => commit(h, { ...h.now, items: [...h.now.items, it] }));
    } else if (d.moved !== d.item) {
      const moved = d.moved;
      apply((h) => commit(h, replaceItem(h.now, moved)));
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
  const sizeOf = inkTool ? WIDTHS[tool] : tool === "text" ? TEXT_SIZES : WIDTHS.pen;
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
              onDoubleClick={(e) => {
                // Double-click words with the select tool to change them.
                if (tool !== "select" || editingRef.current) return;
                const [x, y] = point(e as unknown as ReactPointerEvent<HTMLCanvasElement>);
                const unit = page.w / (e.currentTarget.getBoundingClientRect().width || page.w);
                const hit = itemAt(page.items, x, y, 4 * unit);
                if (hit?.kind === "text") startEditing({ id: hit.id, x: hit.x, y: hit.y, text: hit.text, color: hit.color, size: hit.size }, e.currentTarget);
              }}
            />
            {editing ? (
              <textarea
                ref={textBox}
                className="draw-text-edit"
                aria-label={t("draw.text.label")}
                rows={1}
                value={editing.text}
                spellCheck={false}
                style={{
                  left: `${(editing.x / page.w) * 100}%`,
                  top: `${(editing.y / page.h) * 100}%`,
                  maxWidth: `${((page.w - editing.x) / page.w) * 100}%`,
                  fontSize: editing.size * scale,
                  lineHeight: LINE_HEIGHT,
                  fontFamily: FONT,
                  color: editing.color,
                  // The words' measured box, an em wider for the caret.
                  width: (measureText(editing.text || " ", editing.size).w + editing.size) * scale,
                  height: measureText(editing.text || " ", editing.size).h * scale,
                }}
                onChange={(e) => {
                  const text = e.target.value;
                  setEditing((ed) => (ed ? { ...ed, text } : ed));
                }}
                onKeyDown={(e) => {
                  if (e.nativeEvent.isComposing) return;
                  if (e.key === "Enter" && !e.shiftKey) {
                    e.preventDefault();
                    finishEditing();
                  } else if (e.key === "Escape") {
                    e.preventDefault();
                    e.stopPropagation();
                    cancelEditing();
                  }
                }}
                onBlur={finishEditing}
              />
            ) : null}
            {!page.items.length && !drag.current && !editing ? <p className="draw-empty">{t("draw.empty")}</p> : null}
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
          // The app's own confirm: a sheet from the bottom on a phone.
          <Modal open className="draw-discard" title={t("draw.discard.title")} onClose={() => setAsking(false)} closeButton={false}>
            <p>{t("draw.discard.body")}</p>
            <div className="actions spread">
              <button type="button" className="ghost" autoFocus onClick={() => setAsking(false)}>
                {t("draw.discard.keep")}
              </button>
              <button type="button" className="danger" onClick={onCancel}>
                {t("draw.discard.drop")}
              </button>
            </div>
          </Modal>
        ) : null}
      </div>
    </div>,
    document.body,
  );
}
