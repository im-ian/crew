// An xlsx is a zip of XML, so the text reader refuses it. The panel reads the
// sheets itself and draws the cells, instead of sending the file away.

/** How much of one sheet the panel draws. The rest is named in the footer. */
export const SHEET_ROWS = 400;
export const SHEET_COLS = 40;

const MAX_BOOK = 20 * 1024 * 1024;
const MAX_ENTRY = 32 * 1024 * 1024;

/** One cell covering `rows` by `cols`, starting at `row` and `col`. */
export type SheetMerge = { row: number; col: number; rows: number; cols: number };

/** How one cell is painted. Colors are `#rrggbb`. A border side is CSS shorthand. */
export type SheetLook = {
  bg?: string;
  color?: string;
  bold?: boolean;
  italic?: boolean;
  underline?: boolean;
  /** Font size in points. */
  size?: number;
  font?: string;
  align?: "left" | "center" | "right" | "justify";
  valign?: "top" | "middle" | "bottom";
  wrap?: boolean;
  /** Excel's indent, in character widths. */
  indent?: number;
  edge?: { top?: string; right?: string; bottom?: string; left?: string };
};

export type Sheet = {
  name: string;
  rows: string[][];
  /** Parallel to `rows`. A missing look is an unstyled cell. */
  looks: (SheetLook | undefined)[][];
  merges: SheetMerge[];
  /** Column width in px. A hole is the default width. */
  widths: number[];
  /** Row height in px. A hole is the default height. */
  heights: number[];
  /** The sheet goes on past what the panel draws. */
  cut: boolean;
};

export type SheetBook = { sheets: Sheet[] };

/**
 * Which sheet to show of `book` when the reader was on the one named `name`:
 * that one wherever it now sits, else the first. A tab is kept by its name, so
 * a file that was written again (sheets moved, one renamed or dropped) does
 * not move the reader to another sheet.
 */
export function pickSheet(book: SheetBook, name: string | null): number {
  if (name == null) return 0;
  const at = book.sheets.findIndex((sheet) => sheet.name === name);
  return at < 0 ? 0 : at;
}

export function isSheetPath(path: string): boolean {
  return /\.xls[xm]$/i.test(path);
}

type ZipEntry = { name: string; method: number; compSize: number; offset: number };

/** `.xlsx` / `.xlsm` bytes as sheets of cell text. Dates are `yyyy-mm-dd`. */
export async function readSheet(bytes: Uint8Array): Promise<SheetBook> {
  if (bytes.length > MAX_BOOK) throw new Error("big");
  const entries = zipEntries(bytes);
  const files = new Map<string, ZipEntry>();
  for (const entry of entries) files.set(entry.name, entry);
  const book = await textAt(bytes, files, "xl/workbook.xml");
  if (!book) throw new Error("workbook");
  const bookDoc = xmlDoc(book);
  const rels = xmlDoc((await textAt(bytes, files, "xl/_rels/workbook.xml.rels")) || "<Relationships/>");
  const targetOf = new Map<string, string>();
  for (const rel of rels.getElementsByTagName("Relationship")) {
    const type = rel.getAttribute("Type") ?? "";
    const id = rel.getAttribute("Id");
    const target = rel.getAttribute("Target");
    if (!id || !target || !type.includes("/worksheet")) continue;
    targetOf.set(id, joinZip("xl", target));
  }
  const styles = xmlDoc((await textAt(bytes, files, "xl/styles.xml")) || "<styleSheet/>");
  const themeXml = await textAt(bytes, files, "xl/theme/theme1.xml");
  const theme = themeColors(themeXml ? xmlDoc(themeXml) : null);
  const dates = dateStyles(styles);
  const palette = readLooks(styles, theme);
  const shared = await sharedStrings(bytes, files);
  const sheets: Sheet[] = [];
  for (const sheet of bookDoc.getElementsByTagName("sheet")) {
    const id = sheet.getAttribute("id");
    const target = id ? targetOf.get(id) : undefined;
    const xml = target ? await textAt(bytes, files, target) : "";
    const doc = xml ? xmlDoc(xml) : null;
    sheets.push(readWorksheet(sheet.getAttribute("name") || "Sheet", doc, shared, dates, palette));
  }
  if (!sheets.length) throw new Error("workbook");
  return { sheets };
}

function readWorksheet(
  name: string,
  doc: Document | null,
  shared: string[],
  dates: Set<number>,
  palette: SheetLook[],
): Sheet {
  const grid: string[][] = [];
  const looksGrid: (SheetLook | undefined)[][] = [];
  const heights: number[] = [];
  const merges = readMerges(doc);
  let cut = false;
  if (doc) {
    let rowFallback = 0;
    for (const row of doc.getElementsByTagName("row")) {
      const stated = Number(row.getAttribute("r"));
      const rowIndex = Number.isFinite(stated) && stated > 0 ? stated - 1 : rowFallback;
      rowFallback = rowIndex + 1;
      if (rowIndex >= 0 && rowIndex < SHEET_ROWS) {
        const ht = Number(row.getAttribute("ht"));
        if (ht > 0) heights[rowIndex] = Math.round((ht * 96) / 72);
      }
      const rowStyle = row.getAttribute("s");
      let colFallback = 0;
      for (const cell of row.children) {
        if (cell.tagName !== "c") continue;
        const at = cellAt(cell, rowIndex, colFallback);
        colFallback = at.col + 1;
        const value = cellText(cell, shared, dates);
        if (at.row >= SHEET_ROWS || at.col >= SHEET_COLS) {
          if (value) cut = true;
          continue;
        }
        if (at.row < 0 || at.col < 0) continue;
        while (grid.length <= at.row) {
          grid.push([]);
          looksGrid.push([]);
        }
        const line = grid[at.row];
        const lookLine = looksGrid[at.row];
        while (line.length <= at.col) line.push("");
        while (lookLine.length <= at.col) lookLine.push(undefined);
        line[at.col] = value;
        const styleAt = Number(cell.getAttribute("s") ?? rowStyle ?? "0");
        const look = palette[styleAt];
        if (look && hasLook(look)) lookLine[at.col] = look;
      }
    }
  }
  // A styled empty cell past the last value still occupies a column. Drop those.
  // A paint (a fill or a border) and a merge stay, so the span still has a column.
  for (let r = 0; r < grid.length; r++) {
    const line = grid[r];
    const lookLine = looksGrid[r] ?? [];
    while (
      line.length > 0 &&
      line[line.length - 1] === "" &&
      !painted(lookLine[line.length - 1]) &&
      !insideMerge(merges, r, line.length - 1)
    ) {
      line.pop();
      lookLine.pop();
    }
  }
  let last = -1;
  for (let i = 0; i < grid.length; i++) {
    if (grid[i].some((cell, c) => cell !== "" || painted(looksGrid[i]?.[c]))) last = i;
  }
  const rows = last < 0 ? [] : grid.slice(0, last + 1);
  return {
    name,
    rows,
    looks: last < 0 ? [] : looksGrid.slice(0, last + 1),
    merges: merges.filter((m) => m.row < rows.length),
    widths: readWidths(doc),
    heights: last < 0 ? [] : heights.slice(0, last + 1),
    cut,
  };
}

function hasLook(look: SheetLook): boolean {
  return (
    look.bg != null ||
    look.color != null ||
    look.bold === true ||
    look.italic === true ||
    look.underline === true ||
    look.size != null ||
    look.font != null ||
    look.align != null ||
    look.valign != null ||
    look.wrap === true ||
    look.indent != null ||
    look.edge != null
  );
}

/** A fill or a border is why an empty cell still takes a column. */
function painted(look: SheetLook | undefined): boolean {
  if (!look) return false;
  return Boolean(look.bg || look.edge?.top || look.edge?.right || look.edge?.bottom || look.edge?.left);
}

function readLooks(doc: Document, theme: string[]): SheetLook[] {
  const fonts = elements(doc.getElementsByTagName("fonts")[0], "font");
  const fills = elements(doc.getElementsByTagName("fills")[0], "fill");
  const borders = elements(doc.getElementsByTagName("borders")[0], "border");
  return elements(doc.getElementsByTagName("cellXfs")[0], "xf").map((xf) => {
    const look: SheetLook = {};
    const font = fonts[Number(xf.getAttribute("fontId") ?? "0")];
    if (font) readFont(font, theme, look);
    const bg = readFill(fills[Number(xf.getAttribute("fillId") ?? "0")], theme);
    if (bg) look.bg = bg;
    const edge = readEdge(borders[Number(xf.getAttribute("borderId") ?? "0")], theme);
    if (edge) look.edge = edge;
    readAlign(xf, look);
    return look;
  });
}

function elements(parent: Element | undefined, tag: string): Element[] {
  if (!parent) return [];
  return [...parent.children].filter((node) => node.tagName === tag);
}

function readFont(font: Element, theme: string[], look: SheetLook) {
  if (on(font, "b")) look.bold = true;
  if (on(font, "i")) look.italic = true;
  const underline = font.getElementsByTagName("u")[0];
  if (underline && underline.getAttribute("val") !== "none") look.underline = true;
  const size = Number(font.getElementsByTagName("sz")[0]?.getAttribute("val"));
  if (size > 0) look.size = size;
  const name = font.getElementsByTagName("name")[0]?.getAttribute("val");
  if (name) look.font = name;
  const color = paintOf(font.getElementsByTagName("color")[0] ?? null, theme);
  if (color) look.color = color;
}

/** `<b/>` is on. `<b val="0"/>` is off. */
function on(parent: Element, tag: string): boolean {
  const node = parent.getElementsByTagName(tag)[0];
  if (!node) return false;
  const val = node.getAttribute("val");
  return val !== "0" && val !== "false";
}

function readFill(fill: Element | undefined, theme: string[]): string | undefined {
  const pattern = fill?.getElementsByTagName("patternFill")[0];
  if (!pattern || pattern.getAttribute("patternType") !== "solid") return;
  return paintOf(pattern.getElementsByTagName("fgColor")[0] ?? null, theme);
}

function readEdge(border: Element | undefined, theme: string[]): SheetLook["edge"] | undefined {
  if (!border) return;
  const edge: NonNullable<SheetLook["edge"]> = {};
  for (const side of ["left", "right", "top", "bottom"] as const) {
    const node = border.getElementsByTagName(side)[0];
    const kind = node?.getAttribute("style");
    if (!node || !kind || kind === "none") continue;
    const color = paintOf(node.getElementsByTagName("color")[0] ?? null, theme) ?? "#000000";
    const [width, line] = BORDER_LINE[kind] ?? ["1px", "solid"];
    edge[side] = `${width} ${line} ${color}`;
  }
  return edge.left || edge.right || edge.top || edge.bottom ? edge : undefined;
}

const BORDER_LINE: Record<string, [string, string]> = {
  hair: ["1px", "solid"],
  thin: ["1px", "solid"],
  medium: ["2px", "solid"],
  thick: ["3px", "solid"],
  dashed: ["1px", "dashed"],
  mediumDashed: ["2px", "dashed"],
  dotted: ["1px", "dotted"],
  double: ["3px", "double"],
  dashDot: ["1px", "dashed"],
  mediumDashDot: ["2px", "dashed"],
  dashDotDot: ["1px", "dashed"],
  mediumDashDotDot: ["2px", "dashed"],
  slantDashDot: ["2px", "dashed"],
};

function readAlign(xf: Element, look: SheetLook) {
  const align = xf.getElementsByTagName("alignment")[0];
  if (!align) return;
  const horizontal = align.getAttribute("horizontal");
  if (horizontal === "center" || horizontal === "centerContinuous") look.align = "center";
  else if (horizontal === "right") look.align = "right";
  else if (horizontal === "left") look.align = "left";
  else if (horizontal === "justify") look.align = "justify";
  const vertical = align.getAttribute("vertical");
  if (vertical === "center") look.valign = "middle";
  else if (vertical === "bottom") look.valign = "bottom";
  else if (vertical === "top") look.valign = "top";
  if (align.getAttribute("wrapText") === "1") look.wrap = true;
  const indent = Number(align.getAttribute("indent"));
  if (indent > 0) look.indent = indent;
}

function readWidths(doc: Document | null): number[] {
  const widths: number[] = [];
  for (const col of elements(doc?.getElementsByTagName("cols")[0], "col")) {
    const min = Number(col.getAttribute("min"));
    const max = Number(col.getAttribute("max") ?? col.getAttribute("min"));
    const width = Number(col.getAttribute("width"));
    if (!(width > 0) || !(min > 0)) continue;
    // The width counts characters of the default font, plus Excel's own padding.
    const px = Math.round(width * 8 + 5);
    const end = Math.min(max, SHEET_COLS);
    for (let i = min - 1; i < end; i++) widths[i] = px;
  }
  return widths;
}

/**
 * Spreadsheet `theme` indexes are not the order in the theme file.
 * 0 is the page (lt1), 1 is the text (dk1), then the accents.
 */
const THEME_NAMES = [
  "lt1",
  "dk1",
  "lt2",
  "dk2",
  "accent1",
  "accent2",
  "accent3",
  "accent4",
  "accent5",
  "accent6",
  "hlink",
  "folHlink",
];

function themeColors(doc: Document | null): string[] {
  const found = new Map<string, string>();
  const scheme = doc?.getElementsByTagName("clrScheme")[0];
  if (scheme) {
    for (const child of scheme.children) {
      const paint = child.children[0];
      const hex = paint?.getAttribute("lastClr") || paint?.getAttribute("val") || "";
      if (/^[0-9A-Fa-f]{6}$/.test(hex)) found.set(child.tagName, hex.toUpperCase());
    }
  }
  return THEME_NAMES.map((name) => found.get(name) ?? "000000");
}

function paintOf(node: Element | null, theme: string[]): string | undefined {
  if (!node) return;
  const rgb = node.getAttribute("rgb");
  if (rgb && /^[0-9A-Fa-f]{8}$/.test(rgb)) {
    if (rgb.slice(0, 2).toLowerCase() === "00") return;
    return "#" + rgb.slice(2).toLowerCase();
  }
  if (rgb && /^[0-9A-Fa-f]{6}$/.test(rgb)) return "#" + rgb.toLowerCase();
  const themeAt = node.getAttribute("theme");
  if (themeAt != null && theme[Number(themeAt)]) {
    const base = theme[Number(themeAt)];
    const tint = Number(node.getAttribute("tint") ?? "0");
    return tint ? tintHex(base, tint) : "#" + base.toLowerCase();
  }
  const indexedAt = node.getAttribute("indexed");
  if (indexedAt == null) return;
  const indexed = INDEXED[Number(indexedAt)];
  return indexed ? "#" + indexed.toLowerCase() : undefined;
}

/** Excel lightens toward white and darkens toward black by `tint` (-1..1). */
function tintHex(rrggbb: string, tint: number): string {
  const channel = (hex: string) => parseInt(hex, 16) / 255;
  const [h, s, l] = rgbToHsl(channel(rrggbb.slice(0, 2)), channel(rrggbb.slice(2, 4)), channel(rrggbb.slice(4, 6)));
  const lum = tint < 0 ? l * (1 + tint) : l * (1 - tint) + tint;
  return (
    "#" +
    hslToRgb(h, s, Math.min(1, Math.max(0, lum)))
      .map((n) => Math.round(n * 255).toString(16).padStart(2, "0"))
      .join("")
  );
}

function rgbToHsl(r: number, g: number, b: number): [number, number, number] {
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, l];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h = 0;
  if (max === r) h = (g - b) / d + (g < b ? 6 : 0);
  else if (max === g) h = (b - r) / d + 2;
  else h = (r - g) / d + 4;
  return [h / 6, s, l];
}

function hslToRgb(h: number, s: number, l: number): [number, number, number] {
  if (s === 0) return [l, l, l];
  const q = l < 0.5 ? l * (1 + s) : l + s - l * s;
  const p = 2 * l - q;
  const hue = (t: number) => {
    let x = t;
    if (x < 0) x += 1;
    if (x > 1) x -= 1;
    if (x < 1 / 6) return p + (q - p) * 6 * x;
    if (x < 1 / 2) return q;
    if (x < 2 / 3) return p + (q - p) * (2 / 3 - x) * 6;
    return p;
  };
  return [hue(h + 1 / 3), hue(h), hue(h - 1 / 3)];
}

/** The palette Excel writes when a color is `indexed` rather than rgb or theme. */
const INDEXED = [
  "000000", "FFFFFF", "FF0000", "00FF00", "0000FF", "FFFF00", "FF00FF", "00FFFF",
  "000000", "FFFFFF", "FF0000", "00FF00", "0000FF", "FFFF00", "FF00FF", "00FFFF",
  "800000", "008000", "000080", "808000", "800080", "008080", "C0C0C0", "808080",
  "9999FF", "993366", "FFFFCC", "CCFFFF", "660066", "FF8080", "0066CC", "CCCCFF",
  "000080", "FF00FF", "FFFF00", "00FFFF", "800080", "800000", "008080", "0000FF",
  "00CCFF", "CCFFFF", "CCFFCC", "FFFF99", "99CCFF", "FF99CC", "CC99FF", "FFCC99",
  "3366FF", "33CCCC", "99CC00", "FFCC00", "FF9900", "FF6600", "666699", "969696",
  "003366", "339966", "003300", "333300", "993300", "993366", "333399", "333333",
];

function readMerges(doc: Document | null): SheetMerge[] {
  if (!doc) return [];
  const merges: SheetMerge[] = [];
  for (const node of doc.getElementsByTagName("mergeCell")) {
    const ref = /^([A-Za-z]+)(\d+):([A-Za-z]+)(\d+)$/.exec(node.getAttribute("ref") ?? "");
    if (!ref) continue;
    const row = Number(ref[2]) - 1;
    const col = colIndex(ref[1]);
    const rows = Number(ref[4]) - row;
    const cols = colIndex(ref[3]) - col + 1;
    if (row < 0 || col < 0 || row >= SHEET_ROWS || col >= SHEET_COLS || rows < 1 || cols < 1) continue;
    merges.push({
      row,
      col,
      rows: Math.min(rows, SHEET_ROWS - row),
      cols: Math.min(cols, SHEET_COLS - col),
    });
  }
  return merges;
}

function insideMerge(merges: SheetMerge[], row: number, col: number): boolean {
  return merges.some((m) => row >= m.row && row < m.row + m.rows && col >= m.col && col < m.col + m.cols);
}

function cellAt(cell: Element, rowFallback: number, colFallback: number): { row: number; col: number } {
  const ref = /^([A-Za-z]+)(\d+)$/.exec(cell.getAttribute("r") ?? "");
  if (!ref) return { row: rowFallback, col: colFallback };
  return { row: Number(ref[2]) - 1, col: colIndex(ref[1]) };
}

function colIndex(letters: string): number {
  let n = 0;
  for (const ch of letters.toUpperCase()) n = n * 26 + (ch.charCodeAt(0) - 64);
  return n - 1;
}

function cellText(cell: Element, shared: string[], dates: Set<number>): string {
  const kind = cell.getAttribute("t") ?? "n";
  if (kind === "inlineStr") return texts(cell);
  const raw = cell.getElementsByTagName("v")[0]?.textContent ?? "";
  if (!raw) return cell.getElementsByTagName("f")[0]?.textContent ?? "";
  if (kind === "s") return shared[Number(raw)] ?? "";
  if (kind === "b") return raw === "1" ? "TRUE" : "FALSE";
  if (kind === "str" || kind === "e") return raw;
  const style = Number(cell.getAttribute("s") ?? "0");
  if (dates.has(style)) return formatSerial(Number(raw));
  return raw;
}

function texts(root: Element): string {
  let out = "";
  for (const node of root.getElementsByTagName("t")) {
    if (node.closest("rPh") || node.closest("phoneticPr")) continue;
    out += node.textContent ?? "";
  }
  return out;
}

/** Excel's 1900 date system, including the fake 29 February 1900. */
function formatSerial(serial: number): string {
  if (!Number.isFinite(serial)) return "";
  const whole = Math.floor(serial);
  const frac = serial - whole;
  let days = whole;
  if (whole > 60) days -= 1;
  const date = new Date(Date.UTC(1899, 11, 31) + days * 86_400_000);
  const y = date.getUTCFullYear();
  const m = String(date.getUTCMonth() + 1).padStart(2, "0");
  const d = String(date.getUTCDate()).padStart(2, "0");
  const day = `${y}-${m}-${d}`;
  if (frac < 1e-8) return day;
  const secs = Math.round(frac * 86_400);
  const hh = String(Math.floor(secs / 3600)).padStart(2, "0");
  const mm = String(Math.floor((secs % 3600) / 60)).padStart(2, "0");
  return `${day} ${hh}:${mm}`;
}

const BUILTIN_DATE = new Set([
  14, 15, 16, 17, 18, 19, 20, 21, 22, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 45, 46, 47, 55, 56, 57, 58,
]);

function dateStyles(doc: Document): Set<number> {
  const custom = new Map<number, string>();
  for (const fmt of doc.getElementsByTagName("numFmt")) {
    custom.set(Number(fmt.getAttribute("numFmtId")), fmt.getAttribute("formatCode") ?? "");
  }
  const dates = new Set<number>();
  const xfs = doc.getElementsByTagName("cellXfs")[0];
  if (!xfs) return dates;
  let index = 0;
  for (const xf of xfs.children) {
    if (xf.tagName !== "xf") continue;
    const apply = xf.getAttribute("applyNumberFormat");
    const id = Number(xf.getAttribute("numFmtId") ?? "0");
    const code = custom.get(id) ?? "";
    if (apply !== "0" && apply !== "false" && isDateFormat(id, code)) dates.add(index);
    index++;
  }
  return dates;
}

function isDateFormat(id: number, code: string): boolean {
  const body = code.replace(/"[^"]*"/g, "").replace(/\[[^\]]*\]/g, "");
  if (body) return /[dDyYhHsS]/.test(body);
  return BUILTIN_DATE.has(id);
}

async function sharedStrings(bytes: Uint8Array, files: Map<string, ZipEntry>): Promise<string[]> {
  const xml = await textAt(bytes, files, "xl/sharedStrings.xml");
  if (!xml) return [];
  return [...xmlDoc(xml).getElementsByTagName("si")].map(texts);
}

async function textAt(bytes: Uint8Array, files: Map<string, ZipEntry>, name: string): Promise<string> {
  const entry = files.get(name);
  if (!entry) return "";
  const data = await entryBytes(bytes, entry);
  return new TextDecoder().decode(data);
}

function xmlDoc(xml: string): Document {
  if (xml.includes("<!ENTITY")) throw new Error("entity");
  const plain = xml
    .replace(/xmlns(?::[\w.-]+)?="[^"]*"/g, "")
    .replace(/<(\/?)[\w.-]+:/g, "<$1")
    .replace(/(\s)[\w.-]+:([\w.-]+)=/g, "$1$2=");
  const doc = new DOMParser().parseFromString(plain, "application/xml");
  if (doc.getElementsByTagName("parsererror").length) throw new Error("xml");
  return doc;
}

function joinZip(dir: string, target: string): string {
  const raw = target.replaceAll("\\", "/");
  // A leading slash is the package root. Excel writes `/xl/worksheets/sheet1.xml`,
  // and prefixing `xl/` again would look beside the real sheet.
  const base = raw.startsWith("/") ? "" : dir;
  const parts = `${base}/${raw}`.split("/");
  const out: string[] = [];
  for (const part of parts) {
    if (part === "..") out.pop();
    else if (part && part !== ".") out.push(part);
  }
  return out.join("/");
}

function zipEntries(bytes: Uint8Array): ZipEntry[] {
  let eocd = -1;
  const from = Math.max(0, bytes.length - 22 - 0xffff);
  for (let i = bytes.length - 22; i >= from; i--) {
    if (u32(bytes, i) === 0x06054b50) {
      eocd = i;
      break;
    }
  }
  if (eocd < 0) throw new Error("zip");
  const count = u16(bytes, eocd + 10);
  let at = u32(bytes, eocd + 16);
  if (count === 0xffff || at === 0xffffffff) throw new Error("zip64");
  const entries: ZipEntry[] = [];
  for (let n = 0; n < count; n++) {
    if (u32(bytes, at) !== 0x02014b50) throw new Error("zip");
    const method = u16(bytes, at + 10);
    const compSize = u32(bytes, at + 20);
    const nameLen = u16(bytes, at + 28);
    const extraLen = u16(bytes, at + 30);
    const commentLen = u16(bytes, at + 32);
    const offset = u32(bytes, at + 42);
    if (compSize === 0xffffffff || offset === 0xffffffff) throw new Error("zip64");
    const name = new TextDecoder().decode(bytes.subarray(at + 46, at + 46 + nameLen)).replaceAll("\\", "/");
    if (!name.endsWith("/")) entries.push({ name, method, compSize, offset });
    at += 46 + nameLen + extraLen + commentLen;
  }
  return entries;
}

async function entryBytes(bytes: Uint8Array, entry: ZipEntry): Promise<Uint8Array> {
  if (u32(bytes, entry.offset) !== 0x04034b50) throw new Error("zip");
  const nameLen = u16(bytes, entry.offset + 26);
  const extraLen = u16(bytes, entry.offset + 28);
  const start = entry.offset + 30 + nameLen + extraLen;
  const data = bytes.subarray(start, start + entry.compSize);
  if (entry.method === 0) return data;
  if (entry.method === 8) return inflateRaw(data);
  throw new Error("zip");
}

async function inflateRaw(data: Uint8Array): Promise<Uint8Array> {
  if (typeof DecompressionStream !== "function") throw new Error("inflate");
  const stream = new DecompressionStream("deflate-raw");
  const chunks: Uint8Array[] = [];
  let total = 0;
  const writing = (async () => {
    const writer = stream.writable.getWriter();
    await writer.write(data.slice());
    await writer.close();
  })();
  const reader = stream.readable.getReader();
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.byteLength;
    if (total > MAX_ENTRY) throw new Error("big");
    chunks.push(value);
  }
  await writing;
  const out = new Uint8Array(total);
  let at = 0;
  for (const chunk of chunks) {
    out.set(chunk, at);
    at += chunk.byteLength;
  }
  return out;
}

function u16(bytes: Uint8Array, at: number): number {
  return bytes[at] | (bytes[at + 1] << 8);
}

function u32(bytes: Uint8Array, at: number): number {
  return (bytes[at] | (bytes[at + 1] << 8) | (bytes[at + 2] << 16) | (bytes[at + 3] << 24)) >>> 0;
}
