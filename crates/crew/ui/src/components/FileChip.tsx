import { useLayoutEffect, useRef, useState, type MouseEvent, type ReactNode } from "react";
import { fileChipKind, fitStem, splitChipName, type FileChipKind } from "../fileChip";
import { fileAttrs } from "../fileMenu";
import type { FileTarget } from "../fileRef";
import { FileArchive, FileCode, FileSpreadsheet, FileText, FileX, Folder, ImageIcon } from "../icons";
import { useT } from "../LocaleContext";
import { LockMark } from "./LockMark";

const MARK: Record<FileChipKind, (props: { size?: number }) => ReactNode> = {
  text: FileText,
  sheet: FileSpreadsheet,
  archive: FileArchive,
  image: ImageIcon,
  code: FileCode,
  folder: Folder,
};

/** Next device pixel, so the last kept glyph is not clipped by a fraction. */
function devicePx(width: number): number {
  const dpr = window.devicePixelRatio || 1;
  return Math.ceil((width - 1 / dpr / 100) * dpr) / dpr;
}

/**
 * A file link in a chat bubble: the square chip. The name in the DOM is the
 * whole name. A long stem keeps only the graphemes that fit, and the ellipsis
 * is its own mark after them, so it cannot cover the tail. A missing file is
 * the dashed chip.
 */
export function FileChip({
  name,
  path,
  gone,
  locked,
  href,
  target,
  className,
  onClick,
}: {
  name: string;
  path: string | null;
  gone: boolean;
  locked: boolean;
  href?: string;
  target: FileTarget | null;
  className?: string;
  onClick: (e: MouseEvent<HTMLAnchorElement>) => void;
}) {
  const t = useT();
  const parts = splitChipName(name);
  const nameRef = useRef<HTMLSpanElement>(null);
  const stemBoxRef = useRef<HTMLSpanElement>(null);
  const ellipsisRef = useRef<HTMLSpanElement>(null);
  // Width of the kept stem, or null when the whole stem fits.
  const [stemPx, setStemPx] = useState<number | null>(null);
  useLayoutEffect(() => {
    const nameEl = nameRef.current;
    const stemBox = stemBoxRef.current;
    if (!nameEl || !stemBox || !parts.stem) return;
    const chip = nameEl.closest(".file-chip");
    // Fixed, so a long sample cannot widen the thread. Not clipped: a 0×0 box
    // reports a 0 width in some engines, and then a long name never shortens.
    const measurer = document.createElement("span");
    measurer.setAttribute("aria-hidden", "true");
    measurer.style.cssText =
      "position:fixed;left:0;top:0;visibility:hidden;pointer-events:none;white-space:pre;width:max-content;max-width:none;margin:0;padding:0;border:0;";
    document.body.appendChild(measurer);
    const measure = (sample: string) => {
      const cs = getComputedStyle(nameEl);
      measurer.style.font = cs.font;
      measurer.style.fontFamily = cs.fontFamily;
      measurer.style.fontSize = cs.fontSize;
      measurer.style.fontWeight = cs.fontWeight;
      measurer.style.letterSpacing = cs.letterSpacing;
      measurer.textContent = sample;
      return measurer.getBoundingClientRect().width;
    };
    let live = true;
    let running = false;
    const check = () => {
      if (!live || running) return;
      running = true;
      try {
        const ell = ellipsisRef.current;
        stemBox.style.width = "";
        stemBox.style.flex = "";
        if (ell) ell.style.display = "none";
        const avail = stemBox.getBoundingClientRect().width;
        if (avail <= 0) return;
        const text = parts.stem;
        const full = measure(text);
        if (text && full <= 0) return;
        let next: number | null = null;
        if (full > avail + 0.5) {
          const fitted = fitStem(text, Math.max(0, avail - measure("…")), measure);
          next = fitted.width <= 0 ? 0 : devicePx(fitted.width);
        }
        if (next == null) {
          stemBox.style.width = "";
          stemBox.style.flex = "";
          if (ell) ell.style.display = "none";
        } else {
          stemBox.style.width = `${next}px`;
          stemBox.style.flex = "none";
          if (ell) ell.style.display = "";
        }
        setStemPx((prev) => (prev === next ? prev : next));
      } finally {
        running = false;
      }
    };
    check();
    const ro = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(check);
    if (chip instanceof Element) ro?.observe(chip);
    ro?.observe(nameEl);
    const tail = nameEl.querySelector(".file-chip-tail");
    const ext = nameEl.querySelector(".file-chip-ext");
    if (tail) ro?.observe(tail);
    if (ext) ro?.observe(ext);
    const fonts = document.fonts;
    fonts?.addEventListener("loadingdone", check);
    void fonts?.ready.then(() => check());
    return () => {
      live = false;
      ro?.disconnect();
      fonts?.removeEventListener("loadingdone", check);
      measurer.remove();
    };
  }, [parts.stem]);
  const Mark = gone ? FileX : MARK[fileChipKind(name, path)];
  const cls = ["file-chip", "mention-chip", gone ? "is-gone" : "", className].filter(Boolean).join(" ");
  const body = (
    <>
      <span className="file-chip-ico">
        <Mark size={14} />
      </span>
      <span className="file-chip-name" ref={nameRef}>
        {parts.stem ? (
          <span
            className="file-chip-stem"
            ref={stemBoxRef}
            style={stemPx == null ? undefined : { width: stemPx, flex: "none" }}
          >
            <span className="file-chip-stem-text">{parts.stem}</span>
          </span>
        ) : null}
        {parts.stem ? (
          <span
            className="file-chip-ellipsis"
            aria-hidden="true"
            ref={ellipsisRef}
            style={stemPx == null ? { display: "none" } : undefined}
          />
        ) : null}
        {parts.tail ? <span className="file-chip-tail">{parts.tail}</span> : null}
        {parts.ext ? <span className="file-chip-ext">{parts.ext}</span> : null}
      </span>
      {locked ? <LockMark /> : null}
      {gone ? <span className="file-chip-why">{t("file.gone")}</span> : null}
    </>
  );
  const shared = {
    className: cls,
    title: name,
    ...(target ? { ...fileAttrs(target), "data-file-label": name } : {}),
  };
  if (!href) {
    return (
      <span role="note" {...shared}>
        {body}
      </span>
    );
  }
  return (
    <a href={href} {...shared} onClick={onClick}>
      {body}
    </a>
  );
}
