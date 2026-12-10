import { useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { api } from "../api";
import { diffLines, markable, MARK_MS, useFileWatch } from "../fileLive";
import type { FileTarget } from "../fileRef";
import type { Token } from "../highlight";
import { ExternalLink, FileText, ImageIcon, X } from "../icons";
import { CloseButton } from "./CloseButton";
import { useT } from "../LocaleContext";
import type { MessageKey } from "../locales";
import { isPictureHref, mediaKind, missingReason } from "../markdown";
import { isSheetPath, pickSheet, readSheet, SHEET_COLS, SHEET_ROWS, type SheetBook, type SheetLook } from "../sheet";
import { fileSrc } from "../transport";
import { refusalKey, retryCopy, useShownMedia } from "../hiddenMedia";
import type { TextFile } from "../types";
import { SidePane } from "./SidePane";

/** Past this many lines a file shows plain: coloring it would hold up the panel. */
const HIGHLIGHT_MAX_LINES = 5000;

type Loaded =
  | { state: "loading" }
  | { state: "ok"; file: TextFile }
  | { state: "error"; key: MessageKey };

/** What `read_text_file` refused, as a sentence. */
export function fileErrorKey(err: unknown): MessageKey {
  const msg = String(err);
  if (msg.startsWith("not found")) return "file.notFound";
  if (msg.startsWith("folder")) return "file.folder";
  if (msg.startsWith("binary")) return "file.binary";
  if (msg.startsWith("blocked")) return "file.blocked";
  return "file.failed";
}

/**
 * The line at the top of the view, and how far under the top it starts: what
 * a change keeps still. -1 at the very top, where new lines are rather seen.
 */
function anchorOf(body: HTMLElement | null, lines: string[]): { before: string[]; anchor: number; offset: number } {
  const none = { before: lines, anchor: -1, offset: 0 };
  if (!body || body.scrollTop <= 0) return none;
  const rows = body.querySelectorAll<HTMLElement>(".file-row");
  for (let i = 0; i < rows.length; i++) {
    if (rows[i].offsetTop + rows[i].offsetHeight > body.scrollTop) {
      return { before: lines, anchor: i, offset: rows[i].offsetTop - body.scrollTop };
    }
  }
  return none;
}

/**
 * Where a file that was not found was looked for, home as `~`: the path, and
 * for one a bot wrote relative, the folders under the one it works in.
 */
export function lookedIn(target: FileTarget): { path: string; under?: boolean }[] {
  const home = (p: string) => p.replace(/^\/Users\/[^/]+/, "~");
  const places: { path: string; under?: boolean }[] = [{ path: home(target.path) }];
  if (target.base && target.rel) places.push({ path: home(target.base), under: true });
  return places;
}

/** A file's lines. A last newline ends the last line; it does not start one. */
export function fileLines(text: string): string[] {
  const lines = text.split("\n");
  if (lines.length > 1 && lines[lines.length - 1] === "") lines.pop();
  return lines;
}

/** `/Users/me/x/y.ts` as its name and the folder it sits in, home as `~`. */
export function splitFilePath(path: string): { name: string; dir: string } {
  const at = path.lastIndexOf("/");
  const name = at < 0 ? path : path.slice(at + 1);
  const dir = at < 0 ? "" : path.slice(0, at);
  return { name, dir: dir.replace(/^\/Users\/[^/]+/, "~") };
}

/**
 * What `crew show` of a picture or a video opens: a viewer, not its bytes as
 * text. An svg is a script that draws, so it is not one (#371).
 */
export function fileMedia(path: string): "image" | "video" | null {
  if (isPictureHref(path)) return "image";
  return mediaKind(path) === "video" ? "video" : null;
}

/** A picture or a video, fitted to the panel. Where it did not load, why. */
/** One sheet as a grid. The first row stays put while the rest scrolls. */
function SheetView({ book, at, onPick }: { book: SheetBook; at: number; onPick: (at: number) => void }) {
  const t = useT();
  const page = book.sheets[at] ?? book.sheets[0];
  if (!page) return null;
  const cols = page.rows.reduce((n, row) => Math.max(n, row.length), 0);
  const hasLook = page.looks.some((row) => row.some(Boolean));
  // Excel's column width is a character count. A hole stays at the default.
  const hasWidths = page.widths.some((w) => w > 0);
  const widthAt = (c: number) => page.widths[c] || 72;
  const tablePx = hasWidths ? Array.from({ length: cols }, (_, c) => widthAt(c)).reduce((n, w) => n + w, 0) : 0;
  // A merge is one cell. The cells it covers are not drawn again.
  const span = new Map<string, { rows: number; cols: number }>();
  const covered = new Set<string>();
  for (const merge of page.merges) {
    span.set(`${merge.row}:${merge.col}`, merge);
    for (let r = 0; r < merge.rows; r++) {
      for (let c = 0; c < merge.cols; c++) {
        if (r === 0 && c === 0) continue;
        covered.add(`${merge.row + r}:${merge.col + c}`);
      }
    }
  }
  return (
    <>
      {book.sheets.length > 1 ? (
        <div className="file-sheets" role="tablist">
          {book.sheets.map((item, i) => (
            <button
              key={`${item.name}:${i}`}
              type="button"
              role="tab"
              aria-selected={i === at}
              className={i === at ? "active" : undefined}
              onClick={() => onPick(i)}
            >
              {item.name}
            </button>
          ))}
        </div>
      ) : null}
      {page.rows.length === 0 ? (
        <p className="file-state">{t("file.sheetEmpty")}</p>
      ) : (
        <table
          className={"file-grid" + (hasLook ? " has-look" : "") + (hasWidths ? " has-widths" : "")}
          style={tablePx ? { width: tablePx } : undefined}
        >
          {hasWidths ? (
            <colgroup>
              {Array.from({ length: cols }, (_, c) => (
                <col key={c} style={{ width: widthAt(c) }} />
              ))}
            </colgroup>
          ) : null}
          <tbody>
            {page.rows.map((row, r) => (
              <tr key={r} style={page.heights[r] ? { height: page.heights[r] } : undefined}>
                {Array.from({ length: cols }, (_, c) => {
                  if (covered.has(`${r}:${c}`)) return null;
                  const value = row[c] ?? "";
                  const merge = span.get(`${r}:${c}`);
                  const look = page.looks[r]?.[c];
                  const num = !look?.align && (/^-?\d+(\.\d+)?$/.test(value) || /^\d{4}-\d{2}-\d{2}/.test(value));
                  return (
                    <td
                      key={c}
                      className={num ? "is-num" : undefined}
                      style={cellStyle(look, hasWidths ? widthAt(c) : undefined)}
                      colSpan={merge && merge.cols > 1 ? merge.cols : undefined}
                      rowSpan={merge && merge.rows > 1 ? merge.rows : undefined}
                    >
                      {value || "​"}
                    </td>
                  );
                })}
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </>
  );
}

/** Excel paints for a white page, so a styled cell carries its own colors. */
function cellStyle(look: SheetLook | undefined, width: number | undefined): CSSProperties | undefined {
  if (!look && width == null) return undefined;
  const style: CSSProperties = {};
  if (width != null) style.maxWidth = width;
  if (!look) return style;
  if (look.bg) style.background = look.bg;
  if (look.color) style.color = look.color;
  if (look.bold) style.fontWeight = 700;
  else if (look.size || look.font || look.color) style.fontWeight = 400;
  if (look.italic) style.fontStyle = "italic";
  if (look.underline) style.textDecoration = "underline";
  if (look.size) style.fontSize = `${look.size}pt`;
  if (look.font) style.fontFamily = `"${look.font}", sans-serif`;
  if (look.align) style.textAlign = look.align;
  if (look.valign) style.verticalAlign = look.valign;
  if (look.wrap) style.whiteSpace = "pre-wrap";
  if (look.indent) style.paddingLeft = 10 + look.indent * 8;
  if (look.edge?.top) style.borderTop = look.edge.top;
  if (look.edge?.right) style.borderRight = look.edge.right;
  if (look.edge?.bottom) style.borderBottom = look.edge.bottom;
  if (look.edge?.left) style.borderLeft = look.edge.left;
  return style;
}

function FileMedia({
  kind,
  path,
  version,
  onMissing,
}: {
  kind: "image" | "video";
  path: string;
  version: number;
  /** It did not load: the panel may look for it elsewhere. */
  onMissing?: () => void;
}) {
  const t = useT();
  const [failed, setFailed] = useState(false);
  // Under a hidden folder: the Mac's copy, asked for again when the file changes.
  const shown = useShownMedia(path, version);
  useEffect(() => setFailed(false), [path, version]);
  if (shown.state === "refused") return <p className="file-state">{t(refusalKey(shown.reason), { path })}</p>;
  if (shown.state === "pending") return null;
  if (failed) return <p className="file-state">{t(refusalKey(missingReason(path)), { path })}</p>;
  const fail = () => {
    if (shown.state === "copy" && retryCopy(path, version)) return;
    setFailed(true);
    onMissing?.();
  };
  // A changed file is a new address, or the webview shows the one it kept.
  // A copy is a new file when its source changes.
  const base = fileSrc(shown.state === "copy" ? shown.path : path);
  const src =
    version && shown.state !== "copy"
      ? base.replace(/(#.*)?$/, (hash) => `${base.includes("?") ? "&" : "?"}v=${version}${hash}`)
      : base;
  return kind === "image" ? (
    <img className="file-media" src={src} alt={splitFilePath(path).name} onError={fail} />
  ) : (
    // No autoplay: the first frame and the player's own play button.
    <video
      className="file-media"
      src={src.includes("#") ? src : `${src}#t=0.1`}
      controls
      playsInline
      preload="metadata"
      onError={fail}
    />
  );
}

/**
 * Text, code, or a spreadsheet beside the chat. Text is colored and opened at
 * its line. A spreadsheet is its cells. Files a bot showed together are tabs;
 * `at` is the one shown.
 */
export function FileView({
  files,
  at,
  onPick,
  onCloseTab,
  onClose,
  agent,
}: {
  files: FileTarget[];
  at: number;
  /** The bot whose chat the panel is beside: where a lost relative path is looked for. */
  agent?: string;
  onPick: (at: number) => void;
  /** Drops tab `at` from the panel. The file row in the thread stays. */
  onCloseTab: (at: number) => void;
  onClose: () => void;
}) {
  const t = useT();
  // The file as the bot wrote it, and as found: a relative path that was not
  // under the bot's folder may be found from the folders its chat and tool
  // calls name. The panel then shows the real path.
  const written = files[at] ?? files[0];
  const writtenKey = `${written.path}\0${written.base ?? ""}\0${written.rel ?? ""}`;
  const [moved, setMoved] = useState<{ key: string; path: string } | null>(null);
  const target: FileTarget =
    moved && moved.key === writtenKey ? { path: moved.path, line: written.line } : written;
  const [search, setSearch] = useState<
    { key: string; state: "looking" } | { key: string; state: "done"; found: string[]; looked: string[] } | null
  >(null);
  const [mediaMissing, setMediaMissing] = useState<string | null>(null);
  const bodyRef = useRef<HTMLDivElement>(null);
  const [loaded, setLoaded] = useState<Loaded>({ state: "loading" });
  const [tokens, setTokens] = useState<Token[][] | null>(null);
  const [flashing, setFlashing] = useState(false);
  const media = fileMedia(target.path);
  const sheet = isSheetPath(target.path);
  const [sheetLoad, setSheetLoad] = useState<
    { state: "loading" } | { state: "ok"; book: SheetBook } | { state: "error"; key: MessageKey }
  >({ state: "loading" });
  // The sheet the reader is on, by name: a file written again may move or drop sheets.
  const [sheetName, setSheetName] = useState<string | null>(null);
  const sheetNameNow = useRef<string | null>(null);
  sheetNameNow.current = sheetName;
  // A sheet that was dropped puts the reader on the first one, at its top.
  const sheetToTop = useRef(false);
  const near = target.base && target.rel ? { base: target.base, rel: target.rel } : undefined;
  // The file is looked at only while this view is on screen: the tab shown,
  // the panel open, the bot open. Another tab, or none, is not.
  const watch = useFileWatch(target.path, near);
  const goneNow = useRef(false);
  goneNow.current = watch.gone;
  // The newest version of a file that is there: a deleted one keeps its last picture.
  const mediaVersion = useRef(0);
  if (!watch.gone) mediaVersion.current = watch.version;
  const [marks, setMarks] = useState<{ changed: Set<number>; cuts: Set<number> } | null>(null);
  // What is on screen, so a change reads as one (keeps place and marks lines), not a new file.
  const shown = useRef<string | null>(null);
  const shownSheet = useRef<string | null>(null);
  const fileRef = useRef<TextFile | null>(null);
  const pending = useRef<{ before: string[]; anchor: number; offset: number } | null>(null);

  useEffect(() => {
    if (!sheet) return;
    const refresh = shownSheet.current === target.path;
    if (refresh && goneNow.current) return;
    let gone = false;
    if (!refresh) {
      setSheetLoad({ state: "loading" });
      setSheetName(null);
    }
    const ctrl = new AbortController();
    fetch(fileSrc(target.path), { signal: ctrl.signal })
      .then(async (res) => {
        if (!res.ok) throw new Error(res.status === 404 ? "not found" : "failed");
        const bytes = new Uint8Array(await res.arrayBuffer());
        const book = await readSheet(bytes);
        if (gone) return;
        shownSheet.current = target.path;
        const kept = refresh ? sheetNameNow.current : null;
        const at = pickSheet(book, kept);
        sheetToTop.current = kept != null && book.sheets[at]?.name !== kept;
        setSheetName(book.sheets[at]?.name ?? null);
        setSheetLoad({ state: "ok", book });
      })
      .catch((err) => {
        if (gone || ctrl.signal.aborted) return;
        // A file that went while it was shown keeps what was drawn.
        if (refresh) return;
        setSheetLoad({ state: "error", key: String(err).includes("not found") ? "file.notFound" : "file.failed" });
      });
    return () => {
      gone = true;
      ctrl.abort();
    };
  }, [sheet, target.path, watch.version]);

  useLayoutEffect(() => {
    if (!sheetToTop.current) return;
    sheetToTop.current = false;
    if (bodyRef.current) bodyRef.current.scrollTop = 0;
  }, [sheetLoad]);

  const sheetAt = sheetLoad.state === "ok" ? pickSheet(sheetLoad.book, sheetName) : 0;

  useEffect(() => {
    if (media || sheet) return;
    const key = `${target.path}\0${target.base ?? ""}\0${target.rel ?? ""}`;
    const refresh = shown.current === key;
    if (refresh && goneNow.current) return;
    let gone = false;
    if (!refresh) {
      shown.current = null;
      fileRef.current = null;
      pending.current = null;
      setLoaded({ state: "loading" });
      setTokens(null);
      setMarks(null);
    }
    api
      .readTextFile(target.path, near)
      .then((file) => {
        if (gone) return;
        const before = refresh ? fileRef.current : null;
        if (before && before.text === file.text && before.truncated === file.truncated) return;
        if (before) pending.current = anchorOf(bodyRef.current, fileLines(before.text));
        shown.current = key;
        fileRef.current = file;
        setLoaded({ state: "ok", file });
      })
      .catch((err) => {
        // A file that went or broke while it was shown keeps what was drawn.
        if (!gone && !refresh) setLoaded({ state: "error", key: fileErrorKey(err) });
      });
    return () => {
      gone = true;
    };
    // `near` is `base` and `rel`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [target.path, target.base, target.rel, media, sheet, watch.version]);

  const file = !media && !sheet && loaded.state === "ok" ? loaded.file : null;
  const lines = useMemo(() => (file ? fileLines(file.text) : []), [file]);

  useEffect(() => {
    if (!file || lines.length > HIGHLIGHT_MAX_LINES) return;
    let gone = false;
    // Shiki loads with the first file shown, not with the app.
    void import("../highlight").then(async ({ highlightLines, langFor }) => {
      const lang = langFor(file.path);
      const out = lang ? await highlightLines(lines.join("\n"), lang) : null;
      if (!gone && out && out.length === lines.length) setTokens(out);
    });
    return () => {
      gone = true;
    };
  }, [file, lines]);

  // The asked-for line sits in the middle and flashes once, like a search hit.
  useLayoutEffect(() => {
    const body = bodyRef.current;
    if (!body || !file) return;
    // The same file read again: keep the line the reader was on, mark what changed.
    const was = pending.current;
    pending.current = null;
    if (was) {
      const diff = markable(lines.length) && markable(was.before.length) ? diffLines(was.before, lines) : null;
      if (was.anchor >= 0 && diff) {
        const at = Math.min(diff.moved[was.anchor] ?? was.anchor, lines.length - 1);
        const row = body.querySelector<HTMLElement>(`[data-line="${at + 1}"]`);
        if (row) body.scrollTop = row.offsetTop - was.offset;
      }
      if (!diff || (diff.marked.size === 0 && diff.cuts.size === 0)) return;
      setMarks({ changed: diff.marked, cuts: diff.cuts });
      const id = window.setTimeout(() => setMarks(null), MARK_MS);
      return () => window.clearTimeout(id);
    }
    const row = target.line
      ? body.querySelector<HTMLElement>(`[data-line="${target.line}"]`)
      : null;
    if (row) {
      body.scrollTop = row.offsetTop - body.clientHeight / 2 + row.offsetHeight / 2;
      setFlashing(true);
      const id = window.setTimeout(() => setFlashing(false), 1600);
      return () => window.clearTimeout(id);
    }
    body.scrollTop = 0;
  }, [file, target.line]);

  const missing =
    (!media && !sheet && loaded.state === "error" && loaded.key === "file.notFound") ||
    (sheet && sheetLoad.state === "error" && sheetLoad.key === "file.notFound") ||
    (media != null && mediaMissing === target.path);
  const lookFor = missing && target === written && written.rel && agent ? written.rel : null;
  useEffect(() => {
    if (!lookFor || !agent) return;
    if (search?.key === writtenKey) return;
    let gone = false;
    setSearch({ key: writtenKey, state: "looking" });
    api
      .locateFile(agent, lookFor, written.base)
      .then((found) => {
        if (gone) return;
        setSearch({ key: writtenKey, state: "done", found: found.found, looked: found.looked });
        if (found.found.length === 1) setMoved({ key: writtenKey, path: found.found[0] });
      })
      .catch(() => !gone && setSearch({ key: writtenKey, state: "done", found: [], looked: [] }));
    return () => {
      gone = true;
    };
    // `search` is read only to not ask twice for one file.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [lookFor, agent, writtenKey, written.base]);
  const searched = search?.key === writtenKey ? search : null;
  const places: { path: string; under?: boolean }[] =
    searched?.state === "done" && searched.looked.length
      ? [{ path: lookedIn(written)[0].path }, ...searched.looked.map((dir) => ({ path: dir, under: true }))]
      : lookedIn(written);

  // The colors are of the text before a change until the new ones are made: a row whose text differs is plain.
  const rowTokens = (i: number, line: string): Token[] | null => {
    const row = tokens?.[i];
    return row && row.map((tok) => tok.text).join("") === line ? row : null;
  };
  const { name, dir } = splitFilePath(file?.path ?? target.path);
  const shownSomething = media != null || (sheet ? sheetLoad.state === "ok" : file != null);
  const gutter = String(lines.length).length;

  return (
    <SidePane labelledBy="file-title" focusKey={`${target.path}:${target.line ?? ""}`} className="file-view">
      <div className="titlebar-align" data-tauri-drag-region />
      <header className="peek-head file-head" data-tauri-drag-region="deep">
        {media ? <ImageIcon className="file-head-icon" size={16} /> : <FileText className="file-head-icon" size={16} />}
        <div className="file-head-text">
          <h2 id="file-title" className="file-name" title={file?.path ?? target.path}>
            {name}
            {target.line ? <span className="file-line">:{target.line}</span> : null}
          </h2>
          {dir ? (
            <p className="file-dir">
              <bdi>{dir}</bdi>
            </p>
          ) : null}
        </div>
        <button
          type="button"
          className="head-action"
          title={t("file.openInApp")}
          aria-label={t("file.openInApp")}
          onClick={() => void api.openPath(file?.path ?? target.path).catch(() => null)}
        >
          <ExternalLink />
        </button>
        <CloseButton label={t("file.close")} onClick={onClose} />
      </header>
      {files.length > 1 ? (
        <div className="file-tabs" role="tablist" aria-label={t("file.tabs")}>
          {/* `fileTabs` keeps one tab per path and line, so the key is unique. */}
          {files.map((f, i) => {
            const name = splitFilePath(f.path).name;
            return (
              <div
                key={`${f.path}:${f.line ?? ""}`}
                className={"file-tab" + (i === at ? " active" : "")}
                // A middle click closes a tab, as in a browser.
                onAuxClick={(e) => {
                  if (e.button !== 1) return;
                  e.preventDefault();
                  onCloseTab(i);
                }}
              >
                <button
                  type="button"
                  role="tab"
                  aria-selected={i === at}
                  className="file-tab-pick"
                  title={f.path}
                  onClick={() => onPick(i)}
                >
                  {name}
                  {f.line ? <span className="file-line">:{f.line}</span> : null}
                </button>
                {/* A sibling of the tab button, so closing never picks it. */}
                <button
                  type="button"
                  className="file-tab-close"
                  title={t("file.closeTab")}
                  aria-label={t("file.closeTabNamed", { name })}
                  onClick={() => onCloseTab(i)}
                >
                  <X size={12} />
                </button>
              </div>
            );
          })}
        </div>
      ) : (
        <div />
      )}
      <div
        className={"file-body" + (media ? " is-media" : "") + (watch.gone && shownSomething ? " is-gone" : "") + (sheet ? " is-sheet" : "")}
        style={sheet && sheetLoad.state === "ok" && sheetLoad.book.sheets.length > 1 ? { ["--sheet-tabs" as string]: "36px" } : undefined}
        ref={bodyRef}
      >
        {media ? <FileMedia
            kind={media}
            path={target.path}
            version={mediaVersion.current}
            onMissing={() => setMediaMissing(target.path)}
          /> : null}
        {sheet && sheetLoad.state === "loading" ? <p className="file-state">{t("file.loading")}</p> : null}
        {sheet && sheetLoad.state === "error" ? <p className="file-state">{t(sheetLoad.key)}</p> : null}
        {sheet && sheetLoad.state === "ok" ? (
          <SheetView
            book={sheetLoad.book}
            at={sheetAt}
            onPick={(i) => setSheetName(sheetLoad.book.sheets[i]?.name ?? null)}
          />
        ) : null}
        {!media && !sheet && loaded.state === "loading" ? <p className="file-state">{t("file.loading")}</p> : null}
        {!media && !sheet && loaded.state === "error" ? <p className="file-state">{t(loaded.key)}</p> : null}
        {missing && searched?.state === "looking" ? <p className="file-looked">{t("file.looking")}</p> : null}
        {missing && searched?.state === "done" && searched.found.length > 1 ? (
          <div className="file-looked file-found">
            <p>{t("file.foundMany")}</p>
            <ul>
              {searched.found.map((path) => (
                <li key={path}>
                  <button type="button" onClick={() => setMoved({ key: writtenKey, path })} title={path}>
                    <bdi>{path.replace(/^\/Users\/[^/]+/, "~")}</bdi>
                  </button>
                </li>
              ))}
            </ul>
          </div>
        ) : null}
        {missing && (!media || searched?.state === "done") && searched?.state !== "looking" && !(searched?.state === "done" && searched.found.length > 1) ? (
          <div className="file-looked">
            <p>{t("file.lookedIn")}</p>
            <ul>
              {places.map((place) => (
                <li key={place.path + (place.under ? "/" : "")}>
                  <bdi>{place.under ? t("file.lookedUnder", { dir: place.path }) : place.path}</bdi>
                </li>
              ))}
            </ul>
          </div>
        ) : null}
        {file ? (
          <div className="file-code" style={{ ["--gutter" as string]: `${gutter}ch` }}>
            {lines.map((line, i) => {
              const n = i + 1;
              const hit = target.line === n;
              return (
                <div
                  key={i}
                  className={
                    "file-row" +
                    (hit ? " is-target" : "") +
                    (hit && flashing ? " flash" : "") +
                    (marks?.changed.has(i) ? " is-changed" : "") +
                    (marks?.cuts.has(i) || (i === lines.length - 1 && marks?.cuts.has(lines.length)) ? " is-cut" : "")
                  }
                  data-line={n}
                >
                  <span className="file-num" aria-hidden>
                    {n}
                  </span>
                  <span className="file-src">
                    {rowTokens(i, line)
                      ? rowTokens(i, line)!.map((tok, j) => (
                          <span
                            key={j}
                            style={{ ["--d" as string]: tok.dark, ["--l" as string]: tok.light }}
                          >
                            {tok.text}
                          </span>
                        ))
                      : line || "​"}
                  </span>
                </div>
              );
            })}
          </div>
        ) : null}
      </div>
      {watch.gone && shownSomething ? (
        <div className="peek-foot">
          <p className="peek-note">{t("file.deleted")}</p>
        </div>
      ) : file?.truncated ? (
        <div className="peek-foot">
          <p className="peek-note">{t("file.truncated")}</p>
        </div>
      ) : null}
      {sheet && sheetLoad.state === "ok" && sheetLoad.book.sheets[sheetAt]?.cut ? (
        <div className="peek-foot">
          <p className="peek-note">{t("file.sheetCut", { rows: SHEET_ROWS, cols: SHEET_COLS })}</p>
        </div>
      ) : null}
    </SidePane>
  );
}
