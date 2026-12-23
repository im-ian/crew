import type { ReactNode } from "react";

/** Characters kept after the ellipsis, before the extension. */
const TAIL = 8;

const SHEET = new Set("xls xlsx xlsm csv tsv ods numbers".split(" "));
const ARCHIVE = new Set("zip tar gz tgz bz2 tbz xz txz 7z rar".split(" "));
const IMAGE = new Set("png jpg jpeg gif webp bmp heic heif avif svg ico tif tiff".split(" "));
const CODE = new Set(
  (
    "ts tsx mts cts js jsx mjs cjs rs py go java kt kts swift rb php c h cc cpp hpp cs dart lua " +
    "sh bash zsh css scss vue svelte html htm json jsonc yaml yml toml sql graphql gql xml gradle"
  ).split(" "),
);
const BARE_CODE = new Set(["dockerfile", "makefile"]);
const KNOWN = new Set([...SHEET, ...ARCHIVE, ...IMAGE, ...CODE, "pdf", "doc", "docx", "ppt", "pptx", "txt", "md", "rtf"]);

export type FileChipKind = "text" | "sheet" | "archive" | "image" | "code" | "folder";

/** The words of a link, or the saved file's name when the link has none. */
export function chipLabel(children: ReactNode, path: string | null): string {
  const text = nodeText(children).trim();
  if (text) return text;
  if (!path) return "";
  return path.split(/[\\/]/).pop() || path;
}

/**
 * Stem, the last 8 characters, and the extension. The stem is what ellipsizes.
 * Nothing is inserted between the parts, so a selection is the whole name.
 */
export function splitChipName(name: string): { stem: string; tail: string; ext: string } {
  const trimmed = name.trim();
  const segment = trimmed.split(/[\\/]/).pop() ?? trimmed;
  const ext = segment.match(/(\.[A-Za-z0-9]{1,10})$/)?.[1] ?? "";
  const base = ext ? trimmed.slice(0, trimmed.length - ext.length) : trimmed;
  if (base.length <= TAIL) return { stem: base, tail: "", ext };
  return { stem: base.slice(0, -TAIL), tail: base.slice(-TAIL), ext };
}

type GraphemeSegmenter = { segment(input: string): Iterable<{ segment: string }> };
type GraphemeCtor = new (locales?: string, options?: { granularity: "grapheme" }) => GraphemeSegmenter;

/** Graphemes, so a cut never lands inside an emoji. */
export function graphemes(text: string): string[] {
  const Seg = (Intl as unknown as { Segmenter?: GraphemeCtor }).Segmenter;
  if (typeof Seg !== "function") return Array.from(text);
  return [...new Seg(undefined, { granularity: "grapheme" }).segment(text)].map((part) => part.segment);
}

/**
 * The longest prefix of `text` whose rendered width is within `budget`.
 * `measure` is that width in px. A prefix ends on a grapheme.
 */
export function fitStem(
  text: string,
  budget: number,
  measure: (sample: string) => number,
): { text: string; width: number } {
  if (budget <= 0 || !text) return { text: "", width: 0 };
  const parts = graphemes(text);
  let lo = 0;
  let hi = parts.length;
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2);
    if (measure(parts.slice(0, mid).join("")) <= budget) lo = mid;
    else hi = mid - 1;
  }
  if (lo === 0) return { text: "", width: 0 };
  const prefix = parts.slice(0, lo).join("");
  const width = measure(prefix);
  if (width > budget) return { text: "", width: 0 };
  return { text: prefix, width };
}

/**
 * The kind of icon. The link's own extension wins: a file Crew saved is named
 * `…-spec_pdf`, which is not the name the message wrote.
 */
export function fileChipKind(label: string, path: string | null): FileChipKind {
  const ext = extension(label, false) || extension(path ?? "", true);
  if (SHEET.has(ext)) return "sheet";
  if (ARCHIVE.has(ext)) return "archive";
  if (IMAGE.has(ext)) return "image";
  if (CODE.has(ext)) return "code";
  if (!ext) {
    const bare = (label.trim().split(/[\\/]/).pop() ?? "").toLowerCase();
    if (BARE_CODE.has(bare)) return "code";
    if (path?.endsWith("/") || path?.endsWith("\\")) return "folder";
  }
  return "text";
}

function extension(name: string, uploadUnderscore: boolean): string {
  const base = name.trim().split(/[\\/]/).pop() ?? "";
  const dot = base.match(/\.([A-Za-z0-9]{1,10})$/);
  if (dot) return dot[1].toLowerCase();
  if (!uploadUnderscore) return "";
  const under = base.match(/_([A-Za-z0-9]{1,10})$/);
  const ext = under?.[1].toLowerCase() ?? "";
  return KNOWN.has(ext) ? ext : "";
}

function nodeText(node: ReactNode): string {
  if (node == null || typeof node === "boolean") return "";
  if (typeof node === "string" || typeof node === "number") return String(node);
  if (Array.isArray(node)) return node.map(nodeText).join("");
  if (typeof node === "object" && "props" in node) {
    const props = (node as { props?: { children?: ReactNode } }).props;
    return nodeText(props?.children);
  }
  return "";
}
