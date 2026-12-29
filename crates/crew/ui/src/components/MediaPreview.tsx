import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";
import { api } from "../api";
import { canWriteClipboardImage, writeClipboardImage, type ClipboardPicture } from "../clipboard";
import { holdBack } from "../backClose";
import { imageStep } from "../imageAlbum";
import {
  clampView,
  DOUBLE_CLICK_SCALE,
  FIT,
  MIN_SCALE,
  turnedSize,
  gesturePoint,
  isDoubleTap,
  pinchView,
  PULL_CLOSE_PX,
  pullKind,
  rubberView,
  TAP_SLOP_PX,
  type PinchPair,
  type Tap,
  wheelFactor,
  zoomAt,
  zoomKey,
  ZOOM_STEP,
  DOUBLE_TAP_MS,
  type ZoomView,
} from "../imageZoom";
import { fileName, type MediaKind } from "../markdown";
import { isTypingTarget } from "../shortcuts";
import { onPreviewClose, setPreviewMark, setPreviewSlot, setPreviewSubject } from "../previewNote";
import { previewCanAttach } from "../reply";
import {
  clientToImagePx,
  markedPng,
  placeRegionPop,
  regionBox,
  regionLift,
  spanBox,
  type PictureMarks,
  type PictureRegion,
} from "../pictureRegions";
import { useMobile } from "../mobile";
import { isWeb } from "../web";
import { fileSrc } from "../transport";
import { retryCopy, useShownMedia } from "../hiddenMedia";
import { useLocale, useT } from "../LocaleContext";
import {
  nextRegionNumber,
  originalFor,
  pictureRef,
  sameSentMark,
  sentBoxes,
  sentWhen,
  withDraftNumbers,
  type PictureQuote,
  type SentMark,
} from "../sentMarks";
import { fileAttrs } from "../fileMenu";
import { setFileLock, useLocked } from "../fileLocks";
import { isCrewUpload } from "../uploadGone";
import {
  Lock,
  LockOpen,
  Check,
  ChevronLeft,
  ChevronRight,
  Copy,
  Download,
  Ellipsis,
  Eye,
  EyeOff,
  ExternalLink,
  RotateCcw,
  RotateCw,
  Scan,
  SquareDashed,
  Trash2,
} from "../icons";
import { CloseButton } from "./CloseButton";
import { MissingNote } from "./MissingNote";

export type Shot = {
  src: string;
  alt: string;
  kind: "image" | MediaKind;
  path?: string;
  /** A line under the picture: a question card option's description. */
  caption?: string;
};

/** Areas already sent in this chat. `quotes` skips the fetch, for a test. */
export type SentPreview = {
  agent?: string | null;
  quotes?: PictureQuote[] | null;
  /** Open this message's box, not whichever box shares its number. */
  focus?: SentMark | null;
};

type AreaMode = "off" | "view" | "draw" | "hidden";

/** A question card's pick, offered under its option's picture. */
export type ShotPick = {
  label: string;
  /** Whether the picture at this index belongs to something that can be picked. */
  can: (index: number) => boolean;
  onPick: (index: number) => void;
  /**
   * Several may be on at once. The button then toggles this picture and the
   * view stays open, so the next one can be picked too. One pick leaves this
   * out and still closes the view.
   */
  pressed?: (index: number) => boolean;
  /** The button's words once this picture is on. */
  onLabel?: string;
};

/** Trackpad travel for one picture, and the quiet before the next one counts. */
const SWIPE_FAR = 60;
const SWIPE_REST_MS = 550;

/**
 * Something drawn over the picture answers Escape before the picture does: a
 * confirm, the chat bar's + menu, or the mention and skill list of the bar
 * that has the keys.
 */
function escapeGoesAbove(target: EventTarget | null): boolean {
  if (document.querySelector(".confirm-over, .composer .plus-menu")) return true;
  const bar = target instanceof Element ? target.closest(".composer") : null;
  return !!bar?.querySelector(".mention-menu");
}

/** A web address is already a src. A file goes through the desktop bridge. */
function shownSrc(path: string): string {
  return /^https?:\/\//i.test(path) ? path : fileSrc(path);
}

function regionStyle(box: { x: number; y: number; w: number; h: number }, natural: { w: number; h: number }): {
  left: string;
  top: string;
  width: string;
  height: string;
} {
  return {
    left: `${(box.x / natural.w) * 100}%`,
    top: `${(box.y / natural.h) * 100}%`,
    width: `${(box.w / natural.w) * 100}%`,
    height: `${(box.h / natural.h) * 100}%`,
  };
}

function downloadName(shot: Shot): string {
  if (shot.path) return fileName(shot.path);
  const clean = shot.alt.replace(/[\\/:*?"<>|]/g, " ").trim();
  return clean || "image";
}

function canOpenOut(shot: Shot): boolean {
  return !!shot.path || /^https?:\/\//i.test(shot.src);
}

function openOut(shot: Shot) {
  if (shot.path) void api.openPath(shot.path);
  else if (/^https?:\/\//i.test(shot.src)) void api.openUrl(shot.src);
}

/**
 * How much room the chat bar takes at the bottom of the window while a
 * preview is open: the bar is lifted over the scrim, centred and on the
 * bottom edge whichever half of a split it belongs to, so the picture keeps
 * its own height clear of it. Zero when the page has no bar.
 */
export function composerInset(composer: { top: number; bottom: number } | null): number {
  if (!composer) return 0;
  return Math.max(0, Math.round(composer.bottom - composer.top));
}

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

function blobData(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result || ""));
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });
}

/**
 * The desktop webview cancels an `<a download>` when nothing handles it, so a
 * local file is copied into Downloads and a remote one is written there.
 * A phone's browser saves the anchor itself.
 */
async function saveShot(shot: Shot) {
  const name = downloadName(shot);
  if (!isWeb()) {
    if (shot.path) {
      await api.saveToDownloads({ path: shot.path, name });
      return;
    }
    const res = await fetch(shot.src);
    if (!res.ok) throw new Error(String(res.status));
    await api.saveToDownloads({ name, data: await blobData(await res.blob()) });
    return;
  }
  const res = await fetch(shot.src);
  if (!res.ok) throw new Error(String(res.status));
  const url = URL.createObjectURL(await res.blob());
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  document.body.appendChild(a);
  a.click();
  a.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 1500);
}

export function MediaPreview({
  shots,
  start,
  onClose,
  pick,
  reply = true,
  marks,
  sent,
  onImageError,
}: {
  shots: Shot[];
  start: number;
  onClose: () => void;
  pick?: ShotPick;
  /**
   * The chat bar under the picture, for a note about it. Off when the picture
   * is a thumbnail of the user's own unsent attachment: there is nothing to
   * reply to.
   */
  reply?: boolean;
  /**
   * Whoever holds these pictures keeps their boxes, each picture its own. Left
   * out, the boxes live as long as the picture is open, for the chat bar's note.
   */
  marks?: {
    of: (index: number) => PictureRegion[];
    set: (index: number, next: PictureMarks) => void;
  };
  sent?: SentPreview;
  /** The file could not be shown. The caller may open the marked copy instead. */
  onImageError?: () => void;
}) {
  const t = useT();
  const { locale } = useLocale();
  const mobile = useMobile();
  const closeRef = useRef<HTMLButtonElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const stepRef = useRef<(dir: -1 | 1) => void>(() => {});
  const glanceRef = useRef<((e: WheelEvent) => boolean) | null>(null);
  const swiped = useRef(false);
  const swept = useRef({ n: 0, until: 0 });
  const pendingRef = useRef<-1 | 1 | null>(null);
  const editRef = useRef<{ index: number; fresh: boolean } | null>(null);
  const sentOpenRef = useRef<SentMark | null>(null);
  const closeNoteRef = useRef<(drop: boolean) => void>(() => {});
  const cellRef = useRef<HTMLDivElement>(null);
  const popRef = useRef<HTMLDivElement>(null);
  const noteRef = useRef<HTMLTextAreaElement>(null);
  const boxRefs = useRef<(HTMLSpanElement | null)[]>([]);
  const keptWidth = useRef<number | null>(null);
  const imgRef = useRef<HTMLImageElement>(null);
  const motionRef = useRef<HTMLDivElement>(null);
  const [index, setIndex] = useState(start);
  const [motion, setMotion] = useState("");
  // A step that would drop drawn regions waits here until the reader says so.
  const [pending, setPending] = useState<-1 | 1 | null>(null);
  pendingRef.current = pending;
  // A later `start` is another thumbnail. Arrow keys move `index` only, so a
  // parent re-render that passes the same start leaves the open picture.
  const [openedAt, setOpenedAt] = useState(start);
  if (openedAt !== start) {
    setOpenedAt(start);
    setIndex(start);
    setPending(null);
  }
  // Which file did not load. Kept by its address, so the next one is drawn at once.
  const [failedSrc, setFailedSrc] = useState<string | null>(null);
  const [mode, setMode] = useState<AreaMode>("off");
  const [quotes, setQuotes] = useState<PictureQuote[] | null>(sent?.quotes ?? null);
  const [originalFailed, setOriginalFailed] = useState(false);
  const [sentOpen, setSentOpen] = useState<SentMark | null>(null);
  const [hoverSent, setHoverSent] = useState<SentMark | null>(null);
  const [spin, setSpin] = useState<{ src: string; quarters: number } | null>(null);
  const asked = shots[index] ?? shots[0];
  // A picture or video under a hidden folder is shown from the Mac's copy.
  const shown = useShownMedia(asked?.kind === "audio" ? null : asked?.path);
  const copy = shown.state === "copy" ? shown.path : null;
  const shot = useMemo(() => (asked && copy ? { ...asked, src: fileSrc(copy) } : asked), [asked, copy]);
  const refused = shown.state === "refused" ? shown.reason : null;
  const waiting = shown.state === "pending" || refused != null;
  const failed = !!shot && failedSrc === shot.src;
  // No picture on screen to turn, copy or draw on.
  const noPicture = failed || refused != null;
  const quarters = shot && spin?.src === shot.src ? spin.quarters : 0;
  const turnedRef = useRef(false);
  turnedRef.current = quarters % 2 === 1;
  const copyTimer = useRef<number | undefined>(undefined);
  const copyGen = useRef(0);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  useEffect(() => () => window.clearTimeout(copyTimer.current), []);
  const copyPicture = useCallback(() => {
    if (!shot || shot.kind !== "image" || noPicture || !canWriteClipboardImage()) return;
    const gen = ++copyGen.current;
    const key = `${shot.src}:${quarters}`;
    // A slower earlier copy must not replace the picture copied last.
    const pending = rasterize(shot.src, quarters).then((picture) => {
      if (copyGen.current !== gen) throw new Error("stale");
      return picture;
    });
    void writeClipboardImage(pending).then(
      () => {
        if (copyGen.current !== gen) return;
        setCopiedKey(key);
        window.clearTimeout(copyTimer.current);
        copyTimer.current = window.setTimeout(() => setCopiedKey(null), 1200);
      },
      () => {},
    );
  }, [shot, quarters, noPicture]);
  // The chat bar is lifted over the scrim and moved to the window's middle
  // (styles.css), the one axis the tools, the picture and its name sit on, so
  // a note about the picture can be typed without closing it. It keeps the
  // width it had (`--preview-composer-w`, read before it moves). The picture
  // gives the bar the room it takes, and gives it back as the draft shrinks.
  useEffect(() => {
    if (!reply) return;
    const composer = document.querySelector<HTMLElement>(".chat-split > .composer:not(.split-standin)");
    const frame = document.getElementById("root") ?? document.documentElement;
    const root = document.documentElement;
    // Read once, before the bar is moved: afterwards its width is the one this
    // sets. A second run of this effect (React's checks) keeps the first read.
    if (composer && keptWidth.current == null && !stageRef.current?.classList.contains("has-composer")) {
      keptWidth.current = Math.round(composer.getBoundingClientRect().width);
    }
    if (keptWidth.current != null) root.style.setProperty("--preview-composer-w", `${keptWidth.current}px`);
    const apply = () => {
      const stage = stageRef.current;
      if (!stage) return;
      const inset = composerInset(composer?.getBoundingClientRect() ?? null);
      stage.style.setProperty("--preview-composer", `${inset}px`);
      stage.classList.toggle("has-composer", inset > 0);
    };
    apply();
    const ro = new ResizeObserver(apply);
    ro.observe(frame);
    if (composer) ro.observe(composer);
    window.addEventListener("resize", apply);
    const vv = window.visualViewport;
    vv?.addEventListener("resize", apply);
    vv?.addEventListener("scroll", apply);
    return () => {
      ro.disconnect();
      root.style.removeProperty("--preview-composer-w");
      window.removeEventListener("resize", apply);
      vv?.removeEventListener("resize", apply);
      vv?.removeEventListener("scroll", apply);
    };
  }, [reply]);
  // The chat bar asks for a note about this file while it is open. An unsent
  // attachment's thumbnail does not ask: the bar stays behind the scrim.
  const locked = useLocked(shot?.path);
  const fileLabel = shot ? (shot.path ? fileName(shot.path) : shot.alt) : "";
  const fileRef = shot ? (shot.path ?? (/^https?:\/\//i.test(shot.src) ? shot.src : shot.alt)) : "";
  // A question's picture and an unsent thumbnail do not ride along: only the
  // picture the chat bar is about, and only when it is an image file or a web picture.
  const attach = !pick && previewCanAttach(fileRef, shot?.kind ?? "");
  useEffect(() => {
    if (!reply) return;
    setPreviewSubject({ name: fileLabel, ref: fileRef, attach });
    return () => setPreviewSubject(null);
  }, [reply, fileLabel, fileRef, attach]);
  // A note sent from the chat bar under this picture closes it. The bar asks
  // only after the daemon took the message, so a failed send leaves it up.
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => onPreviewClose(() => close.current()), []);
  // One tap on the picture hides or shows the tools and the name; a pull down on a fitted one closes.
  const [bare, setBare] = useState(false);
  const [more, setMore] = useState(false);
  const gestureRef = useRef<{ tap: () => void; dismiss: () => void }>({ tap: () => {}, dismiss: () => {} });
  gestureRef.current = { tap: () => setBare((b) => !b), dismiss: () => close.current() };
  const zoom = useImageZoom(shot?.kind === "image" ? shot.src : null, stageRef, imgRef, turnedRef, glanceRef, gestureRef);
  // The phone's Back button closes the picture instead of leaving the chat.
  useEffect(() => (isWeb() ? holdBack(() => close.current()) : undefined), []);
  useEffect(() => {
    setMore(false);
  }, [shot?.src]);
  useEffect(() => {
    closeRef.current?.focus();
  }, []);
  useEffect(() => {
    // Coming back to a file tries it again.
    setFailedSrc(null);
  }, [shot?.src, shot?.kind]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // Escape closes the note first, and the picture on the next press. The
      // draft, its reply or edit, and whatever is behind the picture stay.
      if (e.key === "Escape") {
        // 229: the Escape that ends a composition, as WebKit reports it.
        if (e.isComposing || e.keyCode === 229 || document.fullscreenElement) return;
        if (escapeGoesAbove(e.target)) return;
        e.preventDefault();
        e.stopPropagation();
        if (pendingRef.current) {
          setPending(null);
          return;
        }
        // Escape closes the note first. A box just drawn, with nothing
        // written, goes with it. The next Escape still closes the picture.
        if (editRef.current) {
          closeNoteRef.current(true);
          return;
        }
        if (sentOpenRef.current != null) {
          sentOpenRef.current = null;
          setSentOpen(null);
          setHoverSent(null);
          return;
        }
        onClose();
        return;
      }
      // A note being typed in the chat bar keeps its other keys: ⌘C copies the
      // text rather than the picture, and arrows and + − 0 stay in the text.
      if (isTypingTarget(e.target)) return;
      // ⌘C and Ctrl+C copy the picture, turn included. A text selection
      // inside the preview, such as a caption, keeps the browser's own copy.
      if (
        shot?.kind === "image" &&
        canWriteClipboardImage() &&
        !e.repeat &&
        (e.metaKey || e.ctrlKey) &&
        !e.altKey &&
        !e.shiftKey &&
        (e.key === "c" || e.key === "C")
      ) {
        const sel = document.getSelection();
        const node = sel?.anchorNode;
        if (sel && !sel.isCollapsed && node && stageRef.current?.contains(node)) return;
        e.preventDefault();
        e.stopPropagation();
        copyPicture();
        return;
      }
      // Arrows step every shot, a clip included. Zoom keys stay on a picture.
      // A zoomed picture or Select keeps the key so the chat does not scroll,
      // and the step itself decides whether paging is on.
      if (shot && !e.metaKey && !e.altKey && !e.ctrlKey && !e.shiftKey) {
        const next = imageStep(e.key, index, shots.length);
        if (next != null) {
          e.preventDefault();
          e.stopPropagation();
          const dir: -1 | 1 = e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 1;
          stepRef.current(dir);
          return;
        }
      }
      if (!shot || shot.kind !== "image") return;
      // appZoom.ts listens first and leaves these keys alone while this
      // picture is mounted, so + − 0 stay on the picture, with or without ⌘.
      const z = zoomKey(e);
      if (!z) return;
      e.preventDefault();
      e.stopPropagation();
      if (z === "fit") {
        setSpin({ src: shot.src, quarters: 0 });
        zoom.fit();
      } else zoom.step(z === "in" ? ZOOM_STEP : 1 / ZOOM_STEP);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose, shot, index, shots.length, zoom, copyPicture]);
  const [drawn, setDrawn] = useState<PictureRegion[]>([]);
  const pickedMode = useRef("");
  const seenSrc = useRef<string | null>(null);
  const focusLeft = useRef(sent?.focus ?? null);
  const sentRefs = useRef<(HTMLElement | null)[]>([]);
  const hoverTimer = useRef<number | undefined>(undefined);
  sentOpenRef.current = sentOpen;
  gestureRef.current = {
    tap: () => {
      // A note already open takes the tap. The toolbar waits for the next one.
      if (sentOpenRef.current != null && mode !== "draw") {
        sentOpenRef.current = null;
        setSentOpen(null);
        setHoverSent(null);
        return;
      }
      setBare((on) => !on);
    },
    dismiss: () => close.current(),
  };
  const [draft, setDraft] = useState<PictureRegion | null>(null);
  const [edit, setEdit] = useState<{ index: number; fresh: boolean } | null>(null);
  const [lift, setLift] = useState(0);
  const [popAt, setPopAt] = useState<{ left: number; top: number; width: number } | null>(null);
  const [natural, setNatural] = useState({ w: 0, h: 0 });
  const canSelect = reply || !!marks;
  const regions = marks ? marks.of(index) : drawn;
  const setRegions = (next: PictureRegion[]) => {
    if (!marks) setDrawn(next);
    else if (shot) marks.set(index, { src: shot.src, width: natural.w, height: natural.h, regions: next });
  };
  editRef.current = edit;
  closeNoteRef.current = (drop: boolean) => {
    const cur = editRef.current;
    if (!cur) return;
    const list = regions;
    const text = list[cur.index]?.text ?? "";
    if (drop && cur.fresh && !text.trim()) setRegions(list.filter((_, at) => at !== cur.index));
    setEdit(null);
  };
  // A new picture drops the boxes. They belong to the pixels of the one open.
  // The button's mode goes back to that picture's own start, before paint, so
  // draw does not flash onto a picture whose marks are still on the way.
  useLayoutEffect(() => {
    const nextSrc = shot?.src ?? "";
    // The same picture can run this again. Only a different one drops the
    // number the reader asked to open.
    const changed = seenSrc.current != null && seenSrc.current !== nextSrc;
    seenSrc.current = nextSrc;
    if (changed) focusLeft.current = null;
    pickedMode.current = "";
    setMode("off");
    setOriginalFailed(false);
    setSentOpen(null);
    setHoverSent(null);
    window.clearTimeout(hoverTimer.current);
    setDrawn([]);
    setDraft(null);
    setEdit(null);
    setNatural({ w: 0, h: 0 });
    const img = imgRef.current;
    if (!img) return;
    const read = () => {
      if (img.naturalWidth > 0) setNatural({ w: img.naturalWidth, h: img.naturalHeight });
    };
    read();
    img.addEventListener("load", read);
    return () => {
      img.removeEventListener("load", read);
      window.clearTimeout(hoverTimer.current);
    };
  }, [shot?.src]);
  // Quotes already in hand paint at once. Otherwise the daemon reads the chat,
  // including lines the screen has not loaded, and the picture stays up meanwhile.
  useEffect(() => {
    if (sent?.quotes) {
      setQuotes(sent.quotes);
      return;
    }
    const agent = sent?.agent;
    if (!agent) return;
    let dead = false;
    setQuotes(null);
    void api.pictureQuotes(agent).then(
      (rows) => {
        if (!dead) setQuotes(rows);
      },
      () => {
        if (!dead) setQuotes([]);
      },
    );
    return () => {
      dead = true;
    };
  }, [sent?.agent, sent?.quotes]);
  // A marked copy opens the original when that file is still there, so the
  // boxes are not drawn a second time on top of the copy. A web picture is
  // the address it was opened from, which is what the quote stored.
  const looking = pictureRef(shot);
  const openedPath =
    looking && quotes && !originalFailed ? (originalFor(looking, quotes, () => true) ?? looking) : looking;
  const sentList = useMemo(
    () => (openedPath && quotes ? sentBoxes(openedPath, quotes) : []),
    [openedPath, quotes],
  );
  useLayoutEffect(() => {
    if (!shot?.src || quotes === null) return;
    if (pickedMode.current === shot.src) return;
    const next = sentList.length === 0 ? "off" : mobile ? "view" : "draw";
    setMode((cur) => (cur === next ? cur : next));
  }, [shot?.src, quotes, sentList.length, mobile]);
  useLayoutEffect(() => {
    const want = focusLeft.current;
    if (want == null || !pictureRef(shot) || quotes === null) return;
    if (sentList.some((box) => sameSentMark(box, want))) setSentOpen(want);
    focusLeft.current = null;
  }, [shot?.path, shot?.src, quotes, sentList]);
  // The chat bar reads these when the note is sent, and draws them onto a copy.
  useEffect(() => {
    if (!reply || shot?.kind !== "image" || !regions.length || natural.w <= 0) {
      setPreviewMark(null);
      return;
    }
    const src = shot?.src;
    if (!src) {
      setPreviewMark(null);
      return;
    }
    const list = regions;
    const width = natural.w;
    const height = natural.h;
    setPreviewMark({
      width,
      height,
      src,
      regions: list,
      save: async () => {
        const data = await markedPng(src, list, width, height);
        const path = await api.saveUpload("regions.png", data);
        if (!path) throw new Error("save");
        return path;
      },
    });
    return () => setPreviewMark(null);
  }, [reply, shot?.kind, shot?.src, regions, natural]);
  // A new note hides a sent one. Hover is the desktop only, and only while
  // nothing is being written.
  const openMark = edit ? null : sentOpen != null ? sentOpen : !mobile ? hoverSent : null;
  const shownAt = openMark == null ? -1 : sentList.findIndex((box) => sameSentMark(box, openMark));
  const shownSent = shownAt >= 0 ? sentList[shownAt] : null;
  // The note sits beside the box, in screen space, so a turn or a zoom moves
  // the box and leaves the note the size it is. A phone pins it to the screen
  // width and pushes the picture up until the box clears the keyboard.
  // A sent note uses the same place. The picture changing size moves it too.
  useLayoutEffect(() => {
    const place = () => {
      const pop = popRef.current;
      const cell = cellRef.current;
      const anchor = edit
        ? boxRefs.current[edit.index]
        : shownAt >= 0
          ? sentRefs.current[shownAt]
          : null;
      const live = edit ? !!regions[edit.index] : !!shownSent;
      if (!live || !pop || !cell || !anchor) {
        setLift((n) => (n === 0 ? n : 0));
        setPopAt((at) => (at === null ? at : null));
        return;
      }
      const field = pop.querySelector("textarea");
      if (field instanceof HTMLTextAreaElement) {
        field.style.height = "auto";
        const max = mobile ? 130 : 105;
        field.style.height = `${Math.min(field.scrollHeight, max)}px`;
      }
      const box = anchor.getBoundingClientRect();
      const view = cell.getBoundingClientRect();
      const vv = window.visualViewport;
      const screenRight = mobile && vv ? vv.offsetLeft + vv.width : window.innerWidth;
      const limit = mobile && vv ? vv.offsetTop + vv.height : Number.POSITIVE_INFINITY;
      const width = mobile ? Math.max(160, screenRight - 16) : 264;
      const unliftedBottom = box.bottom + lift;
      const nextLift = mobile ? regionLift(unliftedBottom, pop.offsetHeight, limit) : 0;
      const delta = nextLift - lift;
      const placed = placeRegionPop({
        box: { left: box.left, top: box.top - delta, right: box.right, bottom: box.bottom - delta },
        view: { left: view.left, top: view.top, right: view.right, bottom: view.bottom },
        pop: { width, height: pop.offsetHeight },
        phone: mobile,
        screenRight,
        limitBottom: limit,
      });
      const next = { left: placed.left, top: placed.top, width };
      setLift((n) => (n === nextLift ? n : nextLift));
      setPopAt((at) => (at && at.left === next.left && at.top === next.top && at.width === next.width ? at : next));
    };
    place();
    // The chip, a longer draft, or the window can change the picture after
    // the note was placed. The note follows the box it belongs to.
    const ro = new ResizeObserver(place);
    const img = imgRef.current;
    const watched = cellRef.current;
    if (img) ro.observe(img);
    if (watched) ro.observe(watched);
    const vv = window.visualViewport;
    vv?.addEventListener("resize", place);
    vv?.addEventListener("scroll", place);
    window.addEventListener("resize", place);
    return () => {
      ro.disconnect();
      vv?.removeEventListener("resize", place);
      vv?.removeEventListener("scroll", place);
      window.removeEventListener("resize", place);
    };
  }, [edit, regions, mobile, lift, quarters, zoom.view, natural, shownAt, shownSent]);
  // Draw holds the chip's height before a box exists, so the first box and
  // the last one going do not resize the picture under the note. View does not.
  useLayoutEffect(() => {
    setPreviewSlot(mode === "draw" && reply && shot?.kind === "image");
  }, [mode, reply, shot?.kind]);
  useLayoutEffect(() => () => setPreviewSlot(false), []);
  // The note opens before it has a screen position. A plain focus scrolls the
  // picture to chase it. Opening another box focuses again; typing does not.
  useLayoutEffect(() => {
    noteRef.current?.focus({ preventScroll: true });
  }, [edit?.index]);
  if (!shot) return null;
  const rotate = (delta: number) => {
    setSpin({ src: shot.src, quarters: (quarters + delta + 4) % 4 });
    zoom.fit();
  };
  const fitted = zoom.view.scale <= MIN_SCALE && quarters === 0;
  const copied = copiedKey === `${shot.src}:${quarters}`;
  const label =
    shot.alt ||
    (shot.kind === "video" ? t("media.video") : shot.kind === "audio" ? t("media.audio") : t("image.preview"));
  const keep = (e: { stopPropagation: () => void }) => e.stopPropagation();
  // Marks still on the way must not start a box at number 1.
  const marksPending = !!sent?.agent && quotes === null && sent.quotes == null;
  const drawing =
    canSelect && mode === "draw" && !marksPending && shot.kind === "image" && !waiting && !failed;
  const pictureReady = shot.kind === "image" && !waiting && !failed;
  const overlayOn = mode === "view" || mode === "draw";
  // Sent marks follow the button. A draft on a picture that has not been sent
  // stays up while Select is off, so closing the preview and opening it again
  // still shows the box. Hide puts both away.
  const showSent = pictureReady && overlayOn;
  const showDrafts = pictureReady && mode !== "hidden" && (overlayOn || sentList.length === 0);
  const hidesSent = mode === "hidden" || (!mobile && mode === "off" && sentList.length > 0);
  const areaCount = sentList.length + regions.length;
  // The name says the state. aria-pressed is only "drawing", so "보는 중" is
  // not also announced as pressed.
  const regionLabel =
    mode === "draw"
      ? t("image.regionMarking")
      : hidesSent
        ? t("image.regionHidden", { n: areaCount })
        : mode === "view"
          ? t("image.regionViewing", { n: areaCount })
          : t("image.select");
  // A drag while Select is on draws a box in the picture's own pixels. Space
  // still pans, and a press on a number does not start a box. A press that
  // starts on a box draws too, once it moves far enough to be one.
  const trackDraw = (
    host: HTMLElement,
    e: ReactPointerEvent,
    done: (box: PictureRegion | null, how: "box" | "tap" | "cancel") => void,
  ) => {
    const img = imgRef.current;
    if (!img || natural.w <= 0) return;
    const size = { width: natural.w, height: natural.h };
    const start = clientToImagePx(img.getBoundingClientRect(), size, e.clientX, e.clientY, quarters);
    if (!start) return;
    e.stopPropagation();
    e.preventDefault();
    try {
      host.setPointerCapture(e.pointerId);
    } catch {
      /* a test document has no capture */
    }
    const id = e.pointerId;
    const at = (ev: PointerEvent) =>
      clientToImagePx(img.getBoundingClientRect(), size, ev.clientX, ev.clientY, quarters);
    const move = (ev: PointerEvent) => {
      if (ev.pointerId !== id) return;
      // A second finger made this a pinch: the box the first one began is not drawn.
      if (zoom.wasPinched()) {
        setDraft(null);
        return;
      }
      const point = at(ev);
      if (point) setDraft(spanBox(start, point));
    };
    const up = (ev: PointerEvent) => {
      if (ev.pointerId !== id) return;
      host.removeEventListener("pointermove", move);
      host.removeEventListener("pointerup", up);
      host.removeEventListener("pointercancel", up);
      if (zoom.wasPinched() || ev.type === "pointercancel") {
        setDraft(null);
        done(null, "cancel");
        return;
      }
      const point = at(ev) ?? start;
      const box = regionBox(start, point);
      setDraft(null);
      done(box, box ? "box" : "tap");
    };
    host.addEventListener("pointermove", move);
    host.addEventListener("pointerup", up);
    host.addEventListener("pointercancel", up);
  };
  const addBox = (box: PictureRegion) => {
    setRegions(withDraftNumbers(sentList, [...regions, box]));
    setEdit({ index: regions.length, fresh: true });
    setSentOpen(null);
    setHoverSent(null);
  };
  const holdHover = (mark: SentMark | null) => {
    window.clearTimeout(hoverTimer.current);
    if (mark == null) {
      hoverTimer.current = window.setTimeout(() => setHoverSent(null), 160);
      return;
    }
    if (!edit) setHoverSent(mark);
  };
  const keepMode = (next: AreaMode) => {
    if (shot.src) pickedMode.current = shot.src;
    setMode(next);
    setSentOpen(null);
    setHoverSent(null);
    window.clearTimeout(hoverTimer.current);
  };
  const onSelectDown = (e: ReactPointerEvent<HTMLSpanElement>) => {
    if (!drawing || e.button !== 0 || zoom.space) return;
    if ((e.target as HTMLElement).closest("button")) return;
    trackDraw(e.currentTarget, e, (box, how) => {
      if (how === "box" && box) addBox(box);
    });
  };
  const onRegionDown = (e: ReactPointerEvent<HTMLSpanElement>, index: number) => {
    if ((e.target as HTMLElement).closest("button")) {
      e.stopPropagation();
      return;
    }
    if (!drawing || e.button !== 0 || zoom.space) {
      e.stopPropagation();
      return;
    }
    // The picture behind this box must not start a second drag.
    e.stopPropagation();
    trackDraw(e.currentTarget, e, (box, how) => {
      if (how === "box" && box) {
        addBox(box);
        return;
      }
      if (how === "tap") {
        setEdit((cur) => ({ index, fresh: !!cur && cur.index === index && cur.fresh }));
      }
    });
  };
  // A press on a sent box shows its note. A drag, while drawing, starts a new one.
  const onSentDown = (e: ReactPointerEvent<HTMLSpanElement>, mark: SentMark) => {
    if ((e.target as HTMLElement).closest("button")) {
      e.stopPropagation();
      return;
    }
    // View leaves the press to the stage, so a swipe still changes pictures.
    // The click opens the note, unless that press was the swipe.
    if (!drawing || e.button !== 0 || zoom.space) return;
    e.stopPropagation();
    trackDraw(e.currentTarget, e, (box, how) => {
      if (how === "box" && box) {
        addBox(box);
        return;
      }
      if (how === "tap") setSentOpen(mark);
    });
  };
  // Zoom owns the drag. Draw owns a swipe, and the arrows still change pictures.
  const zoomed = zoom.view.scale > MIN_SCALE;
  const swipeOff = zoomed || drawing;
  const play = (name: string) => {
    const el = motionRef.current;
    // The same direction twice keeps the class, so the keyframes would not
    // start again. Take it off, let layout notice, and put the new one on.
    if (el) {
      el.classList.remove("is-next", "is-prev", "is-bounce-next", "is-bounce-prev");
      void el.offsetWidth;
      el.classList.add(name);
    }
    setMotion(name);
  };
  const go = (next: number, dir: -1 | 1) => {
    setDrawn([]);
    setDraft(null);
    setEdit(null);
    setSentOpen(null);
    setHoverSent(null);
    window.clearTimeout(hoverTimer.current);
    setSpin(null);
    zoom.fit();
    play(dir > 0 ? "is-next" : "is-prev");
    setIndex(next);
  };
  const step = (dir: -1 | 1) => {
    if (zoomed || pending) return;
    const next = index + dir;
    if (next < 0 || next >= shots.length) {
      play(dir > 0 ? "is-bounce-next" : "is-bounce-prev");
      return;
    }
    // Boxes that are kept with their picture have nothing to lose.
    if (regions.length && !marks) {
      setPending(dir);
      return;
    }
    go(next, dir);
  };
  stepRef.current = step;
  // A trackpad's horizontal wheel. Positive deltaX is fingers moving left,
  // which brings the next picture, the same way a choice card turns.
  glanceRef.current = (e: WheelEvent) => {
    if (Math.abs(e.deltaX) <= Math.abs(e.deltaY)) return false;
    if (swipeOff) return true;
    const s = swept.current;
    if (Date.now() < s.until) return true;
    s.n += e.deltaX;
    if (Math.abs(s.n) < SWIPE_FAR) return true;
    const dir: -1 | 1 = s.n > 0 ? 1 : -1;
    s.n = 0;
    s.until = Date.now() + SWIPE_REST_MS;
    step(dir);
    return true;
  };
  const onStageDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    zoom.onPointerDown(e);
    if (e.button !== 0 || swipeOff || zoom.space) return;
    const target = e.target as HTMLElement;
    if (target.closest("button, a, input, textarea, .img-preview-ask")) return;
    const id = e.pointerId;
    const x = e.clientX;
    const y = e.clientY;
    const el = e.currentTarget;
    const end = (ev: PointerEvent) => {
      if (ev.pointerId !== id) return;
      el.removeEventListener("pointerup", end);
      el.removeEventListener("pointercancel", end);
      // Two fingers spread or slid: that was a pinch, not a page turn.
      if (zoom.wasPinched()) return;
      const dx = ev.clientX - x;
      const dy = ev.clientY - y;
      if (Math.abs(dx) < SWIPE_FAR || Math.abs(dx) <= Math.abs(dy)) return;
      swiped.current = true;
      // A finger moving left brings the next picture in from the right.
      step(dx < 0 ? 1 : -1);
    };
    el.addEventListener("pointerup", end);
    el.addEventListener("pointercancel", end);
  };
  const canPage = shots.length > 1 && !zoomed;
  // Several picks: the words follow the picture on screen, and a second press takes it off.
  const toggles = !!pick?.pressed;
  const pickedShot = toggles && !!pick?.pressed?.(index);
  return createPortal(
    <div
      ref={stageRef}
      className={
        "img-preview" +
        (zoom.live ? " is-live" : "") +
        (zoom.space ? " is-space" : "") +
        (zoom.view.scale > MIN_SCALE ? " is-zoomed" : "") +
        (drawing ? " is-selecting" : "") +
        (bare ? " is-bare" : "") +
        (reply ? "" : " no-reply")
      }
      role="dialog"
      aria-modal="true"
      aria-label={label}
      onPointerDown={onStageDown}
      onClick={(e) => {
        // A drag that ends off the picture still clicks the backdrop, and
        // a click with Space held is a hand on the picture, not a dismissal.
        if (swiped.current) {
          swiped.current = false;
          return;
        }
        if (zoom.takeDrag() || zoom.space || zoom.wasPinched()) return;
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="img-preview-bar" onMouseDown={keep} onClick={keep}>
        {shot.kind === "image" && !noPicture ? (
          <>
            <button
              type="button"
              className="bar-wide"
              aria-label={t("image.rotateLeft")}
              title={t("image.rotateLeft")}
              onClick={() => rotate(-1)}
            >
              <RotateCcw size={16} />
            </button>
            <button
              type="button"
              className="bar-wide"
              aria-label={t("image.rotateRight")}
              title={t("image.rotateRight")}
              onClick={() => rotate(1)}
            >
              <RotateCw size={16} />
            </button>
            <button
              type="button"
              className="bar-wide"
              aria-label={t("image.zoomFit")}
              title={t("image.zoomFit") + " (0)"}
              disabled={fitted}
              onClick={() => {
                setSpin({ src: shot.src, quarters: 0 });
                zoom.fit();
              }}
            >
              <Scan size={16} />
            </button>
            {(canSelect || areaCount > 0) && !waiting ? (
              <button
                type="button"
                className={
                  "is-region" +
                  (mode === "draw" ? " is-on" : "") +
                  (mode === "view" ? " is-view" : "") +
                  (hidesSent ? " is-hide" : "")
                }
                aria-pressed={mode === "draw"}
                aria-label={regionLabel}
                title={regionLabel}
                disabled={marksPending}
                onClick={() => {
                  if (marksPending) return;
                  if (mobile && mode === "hidden") keepMode("view");
                  else if (mobile && areaCount > 0) keepMode(mode === "draw" ? "view" : "draw");
                  else keepMode(mode === "draw" ? "off" : "draw");
                }}
              >
                <SquareDashed size={16} />
                {(mode === "view" || hidesSent) && areaCount > 0 ? (
                  <span className="img-region-badge">{areaCount}</span>
                ) : null}
              </button>
            ) : null}
            <span className="img-preview-gap" aria-hidden="true" />
          </>
        ) : null}
        {shot.kind === "image" && !noPicture && canWriteClipboardImage() ? (
          <button
            type="button"
            aria-label={copied ? t("common.copied") : t("image.copy")}
            title={(copied ? t("common.copied") : t("image.copy")) + (copied ? "" : " (⌘C)")}
            onClick={copyPicture}
          >
            {copied ? <Check size={16} /> : <Copy size={16} />}
          </button>
        ) : null}
        {shot.path && isCrewUpload(shot.path) ? (
          <button
            type="button"
            className={"bar-wide" + (locked ? " is-on" : "")}
            aria-pressed={locked}
            aria-label={t(locked ? "fileMenu.unlock" : "fileMenu.lock")}
            title={t(locked ? "fileMenu.unlock" : "fileMenu.lock")}
            // A failure leaves the button as it was.
            onClick={() => void setFileLock(shot.path!, !locked).catch(() => {})}
          >
            {locked ? <Lock size={16} /> : <LockOpen size={16} />}
          </button>
        ) : null}
        <button
          type="button"
          aria-label={t("image.download")}
          title={t("image.download")}
          onClick={() => void saveShot(shot)}
        >
          <Download size={16} />
        </button>
        {canOpenOut(shot) ? (
          <button
            type="button"
            className="bar-wide"
            aria-label={t("image.openOut")}
            title={t("image.openOut")}
            onClick={() => openOut(shot)}
          >
            <ExternalLink size={16} />
          </button>
        ) : null}
        {shot.kind === "image" && (!noPicture || canOpenOut(shot)) ? (
          // A phone's bar is too narrow for every tool: the rest wait behind this.
          <button
            type="button"
            className={"bar-more" + (more ? " is-on" : "")}
            aria-haspopup="menu"
            aria-expanded={more}
            aria-label={t("image.more")}
            title={t("image.more")}
            onClick={() => setMore((on) => !on)}
          >
            <Ellipsis size={16} />
          </button>
        ) : null}
        {more && shot.kind === "image" ? (
          <div className="img-preview-more" role="menu">
            {mobile && areaCount > 0 ? (
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  keepMode(mode === "hidden" ? "view" : "hidden");
                  setMore(false);
                }}
              >
                {mode === "hidden" ? <Eye size={16} /> : <EyeOff size={16} />}
                {t(mode === "hidden" ? "image.regionShow" : "image.regionHide")}
              </button>
            ) : null}
            {noPicture ? null : (
              <>
                <button type="button" role="menuitem" onClick={() => { rotate(-1); setMore(false); }}>
                  <RotateCcw size={16} />
                  {t("image.rotateLeft")}
                </button>
                <button type="button" role="menuitem" onClick={() => { rotate(1); setMore(false); }}>
                  <RotateCw size={16} />
                  {t("image.rotateRight")}
                </button>
              </>
            )}
            {shot.path && isCrewUpload(shot.path) ? (
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  setMore(false);
                  void setFileLock(shot.path!, !locked).catch(() => {});
                }}
              >
                {locked ? <Lock size={16} /> : <LockOpen size={16} />}
                {t(locked ? "fileMenu.unlock" : "fileMenu.lock")}
              </button>
            ) : null}
            {canOpenOut(shot) ? (
              <button type="button" role="menuitem" onClick={() => { openOut(shot); setMore(false); }}>
                <ExternalLink size={16} />
                {t("image.openOut")}
              </button>
            ) : null}
          </div>
        ) : null}
        <CloseButton
          ref={closeRef}
          className="img-preview-close"
          label={t("common.close")}
          onMouseDown={keep}
          onClick={onClose}
        />
      </div>
      <div className="img-preview-cell" ref={cellRef}>
        {canPage ? (
          <div className="img-preview-edges">
            <button
              type="button"
              className="img-preview-edge is-prev"
              aria-label={t("image.prev")}
              onClick={() => step(-1)}
            >
              <ChevronLeft size={22} />
            </button>
            <button
              type="button"
              className="img-preview-edge is-next"
              aria-label={t("image.next")}
              onClick={() => step(1)}
            >
              <ChevronRight size={22} />
            </button>
          </div>
        ) : null}
        <div
          ref={motionRef}
          className={"img-preview-motion" + (motion ? " " + motion : "")}
          onAnimationEnd={() => setMotion("")}
        >
        {shot.kind === "image" && !waiting && !failed ? (
          <span
            className="img-preview-frame"
            style={{
              transform: `translate(${zoom.view.x}px, ${zoom.view.y - lift}px) scale(${zoom.view.scale}) rotate(${quarters * 90}deg)`,
            }}
            onPointerDown={onSelectDown}
          >
            <img
              ref={imgRef}
              {...fileAttrs(shot.path ? { path: shot.path } : null)}
              src={openedPath && openedPath !== shot.path ? shownSrc(openedPath) : shot.src}
              alt={shot.alt}
              draggable={false}
              onError={() => {
                // The original we swapped in is gone: stay on the copy, and do not
                // draw the boxes on it. A picture opened on its own address
                // has nothing to swap back to.
                if (shot.path && openedPath && openedPath !== shot.path) {
                  setOriginalFailed(true);
                  return;
                }
                // A copy cleared in Settings is made again, once, as in the chat.
                if (copy && asked.path && retryCopy(asked.path)) return;
                // The caller can show the marked copy. This src is not a failure.
                if (onImageError) {
                  onImageError();
                  return;
                }
                setFailedSrc(shot.src);
              }}
              className={
                [zoom.view.scale > MIN_SCALE ? "is-zoomed" : "", quarters % 2 === 1 ? "is-turned" : ""]
                  .filter(Boolean)
                  .join(" ") || undefined
              }
              onMouseDown={keep}
              onDoubleClick={(e) => {
                if (drawing) return;
                const zoomed = zoom.view.scale > MIN_SCALE;
                zoom.onDoubleClick(e);
                if (zoomed) setSpin({ src: shot.src, quarters: 0 });
              }}
            />
            {natural.w > 0 && (showSent || showDrafts)
              ? [
                  ...(showSent ? sentList : []).map((box, i) => ({
                    kind: "sent" as const,
                    box,
                    i,
                    n: box.n,
                    area: box.w * box.h,
                    key: `s-${box.id}-${box.at}`,
                  })),
                  ...(showDrafts ? regions : []).map((box, i) => ({
                    kind: "draft" as const,
                    box,
                    i,
                    n: box.n ?? i + 1,
                    area: box.w * box.h,
                    key: `d-${i}`,
                  })),
                ]
                  .sort((a, b) => b.area - a.area || a.n - b.n)
                  .map((item, rank) =>
                    item.kind === "sent" ? (
                      <span
                        key={item.key}
                        ref={(el) => {
                          sentRefs.current[item.i] = el;
                        }}
                        className={"img-region is-sent" + (shownAt === item.i && !edit ? " is-now" : "")}
                        style={{ ...regionStyle(item.box, natural), zIndex: rank + 1 }}
                        onPointerDown={(e) => onSentDown(e, { id: item.box.id, at: item.box.at })}
                        onClick={() => {
                          // A drag's click arrives after pointerup. Draw already
                          // opened the new box, so this must not open the sent one.
                          if (drawing || swiped.current) return;
                          setSentOpen({ id: item.box.id, at: item.box.at });
                        }}
                        onMouseEnter={() => {
                          if (!mobile) holdHover({ id: item.box.id, at: item.box.at });
                        }}
                        onMouseLeave={() => {
                          if (!mobile) holdHover(null);
                        }}
                      >
                        <button
                          type="button"
                          className="img-region-n"
                          aria-label={t("image.regionRead", { n: String(item.n) })}
                          onClick={(e) => {
                            e.stopPropagation();
                            setSentOpen({ id: item.box.id, at: item.box.at });
                          }}
                        >
                          {item.n}
                        </button>
                      </span>
                    ) : (
                      <span
                        key={item.key}
                        ref={(el) => {
                          boxRefs.current[item.i] = el;
                        }}
                        className={"img-region" + (edit?.index === item.i ? " is-now" : "")}
                        style={{ ...regionStyle(item.box, natural), zIndex: rank + 1 }}
                        onPointerDown={(e) => onRegionDown(e, item.i)}
                        onClick={() => {
                          // A drag's click arrives after pointerup, and after any
                          // microtask. While drawing, pointerup already opened
                          // the box or drew a new one, so this click must not open
                          // the box underneath.
                          if (drawing) return;
                          setEdit((cur) => ({ index: item.i, fresh: !!cur && cur.index === item.i && cur.fresh }));
                        }}
                      >
                        <button
                          type="button"
                          className="img-region-n"
                          aria-label={t("image.regionEdit", { n: String(item.n) })}
                          onClick={(e) => {
                            e.stopPropagation();
                            setEdit((cur) => ({ index: item.i, fresh: !!cur && cur.index === item.i && cur.fresh }));
                          }}
                        >
                          {item.n}
                        </button>
                      </span>
                    ),
                  )
              : null}
            {natural.w > 0 && draft && drawing ? (
              <span className="img-region is-draft" style={regionStyle(draft, natural)}>
                <span className="img-region-n" aria-hidden="true" style={{ pointerEvents: "none" }}>
                  {nextRegionNumber(sentList, regions)}
                </span>
              </span>
            ) : null}
          </span>
        ) : null}
        {shot.kind === "video" && !failed && !waiting ? (
          <video {...fileAttrs(shot.path ? { path: shot.path } : null)} src={shot.src} controls autoPlay playsInline onError={() => setFailedSrc(shot.src)} onMouseDown={keep} />
        ) : null}
        {shot.kind === "audio" && !failed ? (
          <audio src={shot.src} controls autoPlay onError={() => setFailedSrc(shot.src)} onMouseDown={keep} />
        ) : null}
        {refused || (failed && shot.kind === "image") ? (
          // Where the picture would be. Its name is already under it.
          <div className="img-preview-fail" onMouseDown={keep}>
            {shot.path ? (
              <MissingNote path={shot.path} reason={refused ?? undefined} />
            ) : (
              <p>{t("thread.choiceImageFailed")}</p>
            )}
          </div>
        ) : null}
        </div>
      </div>
      {edit && regions[edit.index] ? (
        <div
          ref={popRef}
          className={"img-region-pop" + (mobile ? " is-phone" : "")}
          style={popAt ? { left: popAt.left, top: popAt.top, width: popAt.width } : undefined}
          onPointerDown={(e) => e.stopPropagation()}
          onMouseDown={keep}
          onClick={keep}
        >
          <textarea
            key={edit.index}
            ref={noteRef}
            rows={1}
            aria-label={t("image.regionWrite")}
            placeholder={t("image.regionWrite")}
            value={regions[edit.index].text ?? ""}
            onChange={(e) => {
              const text = e.target.value;
              const at = edit.index;
              setRegions(regions.map((r, i) => (i === at ? { ...r, text } : r)));
            }}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing || e.keyCode === 229) return;
              if (e.key === "Enter" && !e.shiftKey && !mobile) {
                e.preventDefault();
                closeNoteRef.current(false);
              }
            }}
          />
          <div className="img-region-acts">
            <button
              type="button"
              aria-label={t("image.regionDelete")}
              title={t("image.regionDelete")}
              onClick={() => {
                const at = edit.index;
                setRegions(withDraftNumbers(sentList, regions.filter((_, i) => i !== at)));
                setEdit(null);
              }}
            >
              <Trash2 size={mobile ? 18 : 15} />
            </button>
            <button
              type="button"
              className="is-done"
              aria-label={t("image.regionDone")}
              title={t("image.regionDone")}
              onClick={() => closeNoteRef.current(false)}
            >
              <Check size={mobile ? 18 : 16} />
            </button>
          </div>
        </div>
      ) : shownSent ? (
        <div
          ref={popRef}
          className={"img-region-pop is-read" + (mobile ? " is-phone" : "")}
          style={popAt ? { left: popAt.left, top: popAt.top, width: popAt.width } : undefined}
          onPointerDown={(e) => e.stopPropagation()}
          onMouseDown={keep}
          onClick={keep}
          onMouseEnter={() => window.clearTimeout(hoverTimer.current)}
          onMouseLeave={() => {
            if (!mobile) holdHover(null);
          }}
        >
          <p className="img-region-read">{shownSent.text.trim() || t("thread.regionMarked")}</p>
          {sentWhen(shownSent.ts, locale, t) ? (
            <p className="img-region-when">{sentWhen(shownSent.ts, locale, t)}</p>
          ) : null}
        </div>
      ) : null}
      {pending != null ? (
        <div className="img-preview-ask" role="alertdialog" aria-label={t("image.regionDrop")}>
          <p>{t("image.regionDrop")}</p>
          <div className="img-preview-ask-row">
            <button
              type="button"
              className="is-drop"
              onClick={() => {
                const dir = pending;
                setPending(null);
                go(index + dir, dir);
              }}
            >
              {t("image.regionDropYes")}
            </button>
            <button type="button" onClick={() => setPending(null)}>
              {t("common.cancel")}
            </button>
          </div>
        </div>
      ) : null}
      {fileLabel || (mobile && mode === "draw" && !edit) ? (
        <div className="img-preview-caption" onMouseDown={keep} onClick={keep}>
          <div
            className="img-preview-name"
            {...(mobile && mode === "draw" && !edit ? {} : fileAttrs(shot.path ? { path: shot.path } : null))}
            title={mobile && mode === "draw" && !edit ? t("image.regionDragHint") : fileLabel}
          >
            {mobile && mode === "draw" && !edit ? t("image.regionDragHint") : fileLabel}
          </div>
          {shots.length > 1 ? (
            <span className="img-preview-count">{index + 1} / {shots.length}</span>
          ) : null}
        </div>
      ) : null}
      {shot.caption || (pick && pick.can(index)) ? (
        <div className="img-preview-foot" onMouseDown={keep} onClick={keep}>
          {shot.caption ? <p>{shot.caption}</p> : null}
          {pick && pick.can(index) ? (
            <button
              type="button"
              className={"img-preview-pick" + (pickedShot ? " is-on" : "")}
              aria-pressed={toggles ? pickedShot : undefined}
              onClick={() => {
                pick.onPick(index);
                // One pick is the answer, so the picture goes away. Several stay up.
                if (!toggles) onClose();
              }}
            >
              {pickedShot ? <Check size={16} /> : null}
              {pickedShot && pick.onLabel ? pick.onLabel : pick.label}
            </button>
          ) : null}
        </div>
      ) : null}
      {failed && shot.kind !== "image" ? (
        <div className="img-preview-fail" onMouseDown={keep}>
          <p>{t("media.cantPlay")}</p>
          {shot.path ? (
            <button type="button" onClick={() => void api.openPath(shot.path!)}>
              {t("media.openApp")}
            </button>
          ) : null}
        </div>
      ) : null}
    </div>,
    // #root follows the phone's visible screen. Fixed inside it fills that
    // screen; on the desktop it has no transform, so fixed still covers the window.
    document.getElementById("root") ?? document.body,
  );
}

/**
 * Zoom for the picture in the preview: a trackpad pinch, ⌘-scroll, a
 * two-finger pinch on a touch screen, a double click, or + − 0. A pinch over
 * the preview grows the picture only, never the page behind it. The bar's fit button returns it to the window. A zoomed
 * picture moves with a drag, a Space drag from anywhere, or a plain scroll.
 * A new picture starts fitted.
 */
function useImageZoom(
  src: string | null,
  stageRef: RefObject<HTMLDivElement | null>,
  imgRef: RefObject<HTMLImageElement | null>,
  turnedRef: RefObject<boolean>,
  glanceRef: RefObject<((e: WheelEvent) => boolean) | null>,
  gestureRef: RefObject<{ tap: () => void; dismiss: () => void }>,
) {
  const [view, setView] = useState<ZoomView>(FIT);
  // A pinch or a drag follows the hand; a press of a button eases.
  const [live, setLive] = useState(false);
  const viewRef = useRef(view);
  viewRef.current = view;
  const drag = useRef<{ id: number; x: number; y: number; from: ZoomView; moved: boolean } | null>(null);
  const dragged = useRef(false);
  // Two fingers came down on this touch: a pinch owns it until every finger
  // lifts, so the finger left behind does not pan, page, draw or close.
  const pinched = useRef(false);
  // Space held: a hand that moves the picture from anywhere in the window.
  const [space, setSpace] = useState(false);
  const spaceRef = useRef(false);
  spaceRef.current = space;

  useEffect(() => {
    if (!src) return;
    const isSpace = (e: KeyboardEvent) => e.key === " " || e.code === "Space";
    // Both halves are taken: the focused close button would otherwise take
    // the press as a click and close the preview.
    const onDown = (e: KeyboardEvent) => {
      if (isTypingTarget(e.target)) return;
      if (!isSpace(e) || e.metaKey || e.ctrlKey || e.altKey) return;
      e.preventDefault();
      e.stopPropagation();
      setSpace(true);
    };
    const onUp = (e: KeyboardEvent) => {
      if (!isSpace(e)) return;
      // Focus may have moved into the chat bar while Space was held. The bar
      // keeps the key, but the hand has to drop or the next click will not close.
      if (isTypingTarget(e.target)) {
        setSpace(false);
        return;
      }
      e.preventDefault();
      e.stopPropagation();
      setSpace(false);
    };
    const onBlur = () => setSpace(false);
    window.addEventListener("keydown", onDown, true);
    window.addEventListener("keyup", onUp, true);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("keydown", onDown, true);
      window.removeEventListener("keyup", onUp, true);
      window.removeEventListener("blur", onBlur);
      setSpace(false);
    };
  }, [src]);

  useEffect(() => {
    setView(FIT);
  }, [src]);

  const sizes = useCallback(() => {
    const img = imgRef.current;
    const stage = stageRef.current;
    if (!img || !stage) return null;
    const layout = { width: img.offsetWidth, height: img.offsetHeight };
    return {
      picture: turnedSize(layout, turnedRef.current ? 1 : 0),
      room: { width: stage.clientWidth, height: stage.clientHeight },
    };
  }, [imgRef, stageRef, turnedRef]);

  /**
   * A point on screen, from the picture's fitted centre. Read from layout,
   * which a transform (or one still easing) does not move.
   */
  const pointAt = useCallback(
    (clientX: number, clientY: number) => {
      const img = imgRef.current;
      const stage = stageRef.current;
      if (!img || !stage) return { x: 0, y: 0 };
      const r = stage.getBoundingClientRect();
      // The frame around the picture is positioned, so the picture's offset is
      // only within that frame. Walk up to the stage; a transform does not
      // move offsetLeft, which is what the zoom math wants.
      let x = img.offsetWidth / 2;
      let y = img.offsetHeight / 2;
      let node: HTMLElement | null = img;
      while (node && node !== stage) {
        x += node.offsetLeft;
        y += node.offsetTop;
        const parent: Element | null = node.offsetParent;
        node = parent instanceof HTMLElement ? parent : null;
      }
      return {
        x: clientX - (r.left + x),
        y: clientY - (r.top + y),
      };
    },
    [imgRef, stageRef],
  );

  const zoomBy = useCallback(
    (factor: number, at: { x: number; y: number }) => {
      const s = sizes();
      if (!s) return;
      setView((v) => zoomAt(v, factor, at, s.picture, s.room));
    },
    [sizes],
  );

  /** To a scale, from whatever the last update left: pinch steps can outrun renders. */
  const zoomTo = useCallback(
    (scale: number, at: { x: number; y: number }) => {
      const s = sizes();
      if (!s) return;
      setView((v) => zoomAt(v, scale / v.scale, at, s.picture, s.room));
    },
    [sizes],
  );

  /** A button or key: about the middle of the window. */
  const step = useCallback(
    (factor: number) => {
      const stage = stageRef.current;
      if (!stage) return;
      const r = stage.getBoundingClientRect();
      setLive(false);
      zoomBy(factor, pointAt(r.left + r.width / 2, r.top + r.height / 2));
    },
    [stageRef, zoomBy, pointAt],
  );

  const fit = useCallback(() => {
    setLive(false);
    setView(FIT);
  }, []);

  useEffect(() => {
    const stage = stageRef.current;
    if (!stage || !src) return;
    let settle = 0;
    const calm = () => {
      window.clearTimeout(settle);
      settle = window.setTimeout(() => setLive(false), 120);
    };
    // Not React's onWheel: that listener is passive and cannot keep the
    // window from scrolling or zooming itself.
    const onWheel = (e: WheelEvent) => {
      if (e.ctrlKey || e.metaKey) {
        e.preventDefault();
        setLive(true);
        calm();
        zoomBy(wheelFactor(e.deltaY), pointAt(e.clientX, e.clientY));
        return;
      }
      if (viewRef.current.scale <= MIN_SCALE) {
        // Fitted: a sideways stroke turns the page. A zoomed one still pans.
        if (glanceRef.current?.(e)) e.preventDefault();
        return;
      }
      e.preventDefault();
      const s = sizes();
      if (!s) return;
      setLive(true);
      calm();
      setView((v) => clampView({ ...v, x: v.x - e.deltaX, y: v.y - e.deltaY }, s.picture, s.room));
    };
    // The last spot a mouse or trackpad pointer was over the picture, for a
    // gesture event that carries none.
    let cursor: { x: number; y: number } | null = null;
    const onPointerMove = (e: PointerEvent) => {
      if (e.pointerType !== "touch") cursor = { x: e.clientX, y: e.clientY };
    };
    const middle = () => {
      const r = stage.getBoundingClientRect();
      return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    };
    // Fingers on the screen. A pinch here grows the picture, not the page:
    // taking the two-finger touch is what stops a phone's own page zoom.
    let fingers = 0;
    let pinch: { from: ZoomView; start: PinchPair } | null = null;
    const pairOf = (list: TouchList): PinchPair | null => {
      const a = list[0];
      const b = list[1];
      if (!a || !b) return null;
      return {
        dist: Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY),
        mid: pointAt((a.clientX + b.clientX) / 2, (a.clientY + b.clientY) / 2),
      };
    };
    const beginPinch = (list: TouchList) => {
      const start = pairOf(list);
      pinch = start && start.dist > 0 ? { from: viewRef.current, start } : null;
    };
    // A tap with one finger that did not travel, for the double tap: iOS sends no dblclick.
    let down: { x: number; y: number; moved: boolean } | null = null;
    let lastTap: Tap | null = null;
    let tapTimer = 0;
    // One finger on a zoomed picture carries it; on a fitted one, a pull down closes it.
    let hand: { x: number; y: number; from: ZoomView; kind: "pan" | "pull" | "side" | null } | null = null;
    // The tools and buttons keep their own presses.
    const OWN = "button, a, input, textarea, .img-preview-ask, .img-preview-more, .img-preview-edge";
    const setPull = (px: number) => {
      stage.style.setProperty("--pull", `${px}px`);
      stage.style.setProperty("--pull-fade", String(Math.min(1, px / (PULL_CLOSE_PX * 2))));
    };
    const endPull = () => {
      stage.classList.remove("is-pulling");
      stage.style.removeProperty("--pull");
      stage.style.removeProperty("--pull-fade");
    };
    const beginHand = (t0: Touch, target: EventTarget | null) => {
      const own = target instanceof Element && target.closest(OWN);
      hand = own ? null : { x: t0.clientX, y: t0.clientY, from: viewRef.current, kind: null };
      if (hand && viewRef.current.scale > MIN_SCALE) hand.kind = "pan";
    };
    const onTouchStart = (e: TouchEvent) => {
      if (fingers === 0 && e.touches.length === 1) pinched.current = false;
      fingers = e.touches.length;
      down = e.touches.length === 1 ? { x: e.touches[0].clientX, y: e.touches[0].clientY, moved: false } : null;
      if (e.touches.length === 1) beginHand(e.touches[0], e.target);
      else hand = null;
      if (e.touches.length < 2) return;
      e.preventDefault();
      pinched.current = true;
      drag.current = null;
      setLive(true);
      beginPinch(e.touches);
    };
    const onTouchMove = (e: TouchEvent) => {
      if (down && e.touches.length === 1) {
        const t0 = e.touches[0];
        if (Math.hypot(t0.clientX - down.x, t0.clientY - down.y) > TAP_SLOP_PX) down.moved = true;
      }
      if (e.touches.length === 1 && hand) {
        const t0 = e.touches[0];
        const dx = t0.clientX - hand.x;
        const dy = t0.clientY - hand.y;
        if (hand.kind === "pan") {
          const s = sizes();
          if (s) {
            e.preventDefault();
            setLive(true);
            setView(rubberView({ ...hand.from, x: hand.from.x + dx, y: hand.from.y + dy }, s.picture, s.room));
          }
          return;
        }
        // A fitted picture: down is a pull to close, a sideways stroke is paging (the stage's pointer code).
        if (hand.kind === null && !stage.classList.contains("is-selecting")) hand.kind = pullKind(dx, dy);
        if (hand.kind === "pull") {
          e.preventDefault();
          stage.classList.add("is-pulling");
          setPull(Math.max(0, dy));
        }
        return;
      }
      if (e.touches.length < 2) return;
      e.preventDefault();
      if (!pinch) beginPinch(e.touches);
      const now = pairOf(e.touches);
      const s = sizes();
      if (!pinch || !now || !s) return;
      const { from, start } = pinch;
      setView(pinchView(from, start, now, s.picture, s.room));
    };
    const onTouchEnd = (e: TouchEvent) => {
      fingers = e.touches.length;
      const tapped = down;
      down = null;
      const was = hand;
      hand = null;
      if (was?.kind === "pull") {
        const pulled = (e.changedTouches[0]?.clientY ?? was.y) - was.y;
        endPull();
        if (e.type === "touchend" && pulled >= PULL_CLOSE_PX) gestureRef.current?.dismiss();
        return;
      }
      if (was?.kind === "pan") {
        // Let go past an edge and the picture eases back inside it.
        const s = sizes();
        setLive(false);
        if (s) setView((v) => clampView(v, s.picture, s.room));
      }
      // A finger left after a pinch carries on as a hand from where the picture is.
      if (e.touches.length === 1 && pinched.current && e.touches[0]) {
        const rest = e.touches[0];
        hand = { x: rest.clientX, y: rest.clientY, from: viewRef.current, kind: viewRef.current.scale > MIN_SCALE ? "pan" : "side" };
      }
      const lifted = e.changedTouches[0];
      if (
        tapped &&
        !tapped.moved &&
        fingers === 0 &&
        !pinched.current &&
        lifted &&
        e.type === "touchend" &&
        e.target instanceof HTMLImageElement &&
        !stage.classList.contains("is-selecting")
      ) {
        const tap = { t: e.timeStamp, x: lifted.clientX, y: lifted.clientY };
        if (isDoubleTap(lastTap, tap)) {
          lastTap = null;
          window.clearTimeout(tapTimer);
          // The second tap is this gesture: no click or dblclick of its own after it.
          if (e.cancelable) e.preventDefault();
          setLive(false);
          if (viewRef.current.scale > MIN_SCALE) setView(FIT);
          else zoomBy(DOUBLE_CLICK_SCALE, pointAt(tap.x, tap.y));
          return;
        }
        lastTap = tap;
        // Not a double tap once the window for a second one has passed: a single tap.
        window.clearTimeout(tapTimer);
        tapTimer = window.setTimeout(() => gestureRef.current?.tap(), DOUBLE_TAP_MS);
      } else if (e.touches.length > 0 || pinched.current) {
        lastTap = null;
      }
      if (!pinch && !pinched.current) return;
      // A third finger lifting leaves two: carry on from where the picture is.
      if (e.touches.length >= 2) {
        beginPinch(e.touches);
        return;
      }
      pinch = null;
      setLive(false);
    };
    // WebKit reports a trackpad pinch as gesture events, not wheel steps. A
    // phone sends them too, alongside the touches above, which do the zooming.
    let pinchFrom = 1;
    const onGestureStart = (e: Event) => {
      e.preventDefault();
      if (fingers > 0) return;
      pinchFrom = viewRef.current.scale;
      setLive(true);
    };
    const onGestureChange = (e: Event) => {
      e.preventDefault();
      if (fingers > 0) return;
      const g = e as Event & { scale: number; clientX?: number; clientY?: number };
      if (!Number.isFinite(g.scale) || g.scale <= 0) return;
      const at = gesturePoint(g, cursor ?? middle());
      zoomTo(pinchFrom * g.scale, pointAt(at.x, at.y));
    };
    const onGestureEnd = (e: Event) => {
      e.preventDefault();
      if (fingers > 0) return;
      setLive(false);
    };
    // A smaller window shrinks the room a zoomed picture may move in.
    const onResize = () => {
      const s = sizes();
      if (s) setView((v) => clampView(v, s.picture, s.room));
    };
    window.addEventListener("resize", onResize);
    stage.addEventListener("wheel", onWheel, { passive: false });
    stage.addEventListener("pointermove", onPointerMove);
    stage.addEventListener("touchstart", onTouchStart, { passive: false });
    stage.addEventListener("touchmove", onTouchMove, { passive: false });
    stage.addEventListener("touchend", onTouchEnd);
    stage.addEventListener("touchcancel", onTouchEnd);
    stage.addEventListener("gesturestart", onGestureStart);
    stage.addEventListener("gesturechange", onGestureChange);
    stage.addEventListener("gestureend", onGestureEnd);
    return () => {
      window.clearTimeout(settle);
      window.clearTimeout(tapTimer);
      endPull();
      window.removeEventListener("resize", onResize);
      stage.removeEventListener("wheel", onWheel);
      stage.removeEventListener("pointermove", onPointerMove);
      stage.removeEventListener("touchstart", onTouchStart);
      stage.removeEventListener("touchmove", onTouchMove);
      stage.removeEventListener("touchend", onTouchEnd);
      stage.removeEventListener("touchcancel", onTouchEnd);
      stage.removeEventListener("gesturestart", onGestureStart);
      stage.removeEventListener("gesturechange", onGestureChange);
      stage.removeEventListener("gestureend", onGestureEnd);
    };
  }, [stageRef, src, sizes, zoomBy, zoomTo, pointAt, glanceRef, gestureRef]);

  /**
   * A drag on the zoomed picture, or anywhere with Space held, moves it.
   * The stage listens, so a Space drag can start on the backdrop.
   */
  const onPointerDown = useCallback(
    (e: ReactPointerEvent<HTMLElement>) => {
      dragged.current = false;
      if (e.button !== 0 || viewRef.current.scale <= MIN_SCALE) return;
      // A finger's drag is the touch handlers' (with the give past an edge).
      if (e.pointerType === "touch") return;
      const target = e.target as HTMLElement;
      if (target.closest("button")) return;
      if (!spaceRef.current && target !== imgRef.current) return;
      const el = e.currentTarget;
      el.setPointerCapture(e.pointerId);
      drag.current = { id: e.pointerId, x: e.clientX, y: e.clientY, from: viewRef.current, moved: false };
      setLive(true);
      const onMove = (ev: PointerEvent) => {
        const d = drag.current;
        if (!d || ev.pointerId !== d.id || pinched.current) return;
        const dx = ev.clientX - d.x;
        const dy = ev.clientY - d.y;
        if (!d.moved && Math.hypot(dx, dy) < 3) return;
        d.moved = true;
        const s = sizes();
        if (!s) return;
        setView(clampView({ ...d.from, x: d.from.x + dx, y: d.from.y + dy }, s.picture, s.room));
      };
      const onUp = (ev: PointerEvent) => {
        const d = drag.current;
        if (!d || ev.pointerId !== d.id) return;
        dragged.current = d.moved;
        drag.current = null;
        setLive(false);
        el.removeEventListener("pointermove", onMove);
        el.removeEventListener("pointerup", onUp);
        el.removeEventListener("pointercancel", onUp);
      };
      el.addEventListener("pointermove", onMove);
      el.addEventListener("pointerup", onUp);
      el.addEventListener("pointercancel", onUp);
    },
    [sizes, imgRef],
  );

  const onDoubleClick = useCallback(
    (e: ReactMouseEvent<HTMLImageElement>) => {
      setLive(false);
      if (viewRef.current.scale > MIN_SCALE) {
        setView(FIT);
        return;
      }
      zoomBy(DOUBLE_CLICK_SCALE, pointAt(e.clientX, e.clientY));
    },
    [zoomBy, pointAt],
  );

  /** True once after a drag, so the click that ends it does not close. */
  const takeDrag = useCallback(() => {
    const was = dragged.current;
    dragged.current = false;
    return was;
  }, []);

  /** True while a touch that had two fingers on it is still down, or just ended. */
  const wasPinched = useCallback(() => pinched.current, []);

  return useMemo(
    () => ({ view, live, space, step, fit, onPointerDown, onDoubleClick, takeDrag, wasPinched }),
    [view, live, space, step, fit, onPointerDown, onDoubleClick, takeDrag, wasPinched],
  );
}
