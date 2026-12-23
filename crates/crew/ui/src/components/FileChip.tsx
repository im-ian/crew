import { useLayoutEffect, useRef, useState, type MouseEvent, type ReactNode } from "react";
import { fileChipKind, splitChipName, type FileChipKind } from "../fileChip";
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

/**
 * A file link in a chat bubble: the square chip. The name in the DOM is the
 * whole name; only the stem ellipsizes. A missing file is the dashed chip.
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
  const stemRef = useRef<HTMLSpanElement>(null);
  const [clip, setClip] = useState(false);
  useLayoutEffect(() => {
    const el = stemRef.current;
    if (!el) return;
    const check = () => setClip(el.scrollWidth > el.clientWidth + 1);
    check();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(check);
    ro.observe(el);
    return () => ro.disconnect();
  }, [parts.stem]);
  const Mark = gone ? FileX : MARK[fileChipKind(name, path)];
  const cls = ["file-chip", "mention-chip", gone ? "is-gone" : "", className].filter(Boolean).join(" ");
  const body = (
    <>
      <span className="file-chip-ico">
        <Mark size={14} />
      </span>
      <span className="file-chip-name">
        {parts.stem ? (
          <span className={"file-chip-stem" + (clip ? " is-clip" : "")}>
            <span className="file-chip-stem-text" ref={stemRef}>
              {parts.stem}
            </span>
          </span>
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
