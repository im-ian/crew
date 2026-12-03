/**
 * @vitest-environment happy-dom
 */
import { deflateRawSync } from "node:zlib";
import { describe, expect, it } from "vitest";
import { isSheetPath, pickSheet, readSheet, type SheetBook } from "./sheet";

function zip(files: Record<string, Uint8Array | string>, deflate: string[] = []): Uint8Array {
  const enc = new TextEncoder();
  const locals: Uint8Array[] = [];
  const central: Uint8Array[] = [];
  let offset = 0;
  for (const [name, raw] of Object.entries(files)) {
    const plain = typeof raw === "string" ? enc.encode(raw) : raw;
    const stored = !deflate.includes(name);
    const data = stored ? plain : deflateRawSync(plain);
    const nameBytes = enc.encode(name);
    const local = new Uint8Array(30 + nameBytes.length + data.length);
    const view = new DataView(local.buffer);
    view.setUint32(0, 0x04034b50, true);
    view.setUint16(8, stored ? 0 : 8, true);
    view.setUint32(18, data.length, true);
    view.setUint32(22, plain.length, true);
    view.setUint16(26, nameBytes.length, true);
    local.set(nameBytes, 30);
    local.set(data, 30 + nameBytes.length);
    locals.push(local);
    const cen = new Uint8Array(46 + nameBytes.length);
    const cv = new DataView(cen.buffer);
    cv.setUint32(0, 0x02014b50, true);
    cv.setUint16(10, stored ? 0 : 8, true);
    cv.setUint32(20, data.length, true);
    cv.setUint32(24, plain.length, true);
    cv.setUint16(28, nameBytes.length, true);
    cv.setUint32(42, offset, true);
    cen.set(nameBytes, 46);
    central.push(cen);
    offset += local.length;
  }
  const centralStart = offset;
  const centralSize = central.reduce((n, part) => n + part.length, 0);
  const eocd = new Uint8Array(22);
  const ev = new DataView(eocd.buffer);
  ev.setUint32(0, 0x06054b50, true);
  ev.setUint16(8, central.length, true);
  ev.setUint16(10, central.length, true);
  ev.setUint32(12, centralSize, true);
  ev.setUint32(16, centralStart, true);
  const parts = [...locals, ...central, eocd];
  const out = new Uint8Array(parts.reduce((n, part) => n + part.length, 0));
  let at = 0;
  for (const part of parts) {
    out.set(part, at);
    at += part.length;
  }
  return out;
}

const book = `<?xml version="1.0"?>
<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="평가" sheetId="1" r:id="rId1"/>
    <sheet name="빈칸" sheetId="2" r:id="rId2"/>
  </sheets>
</workbook>`;

const rels = `<?xml version="1.0"?>
<Relationships>
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
</Relationships>`;

const strings = `<?xml version="1.0"?>
<sst>
  <si><t>이름</t></si>
  <si><r><t>임</t></r><r><t>대호</t></r></si>
</sst>`;

const styles = `<?xml version="1.0"?>
<styleSheet>
  <numFmts>
    <numFmt numFmtId="164" formatCode="yyyy&quot;년&quot; m&quot;월&quot; d&quot;일&quot;"/>
  </numFmts>
  <cellXfs>
    <xf numFmtId="0"/>
    <xf numFmtId="14" applyNumberFormat="1"/>
    <xf numFmtId="164" applyNumberFormat="1"/>
    <xf numFmtId="14" applyNumberFormat="0"/>
  </cellXfs>
</styleSheet>`;

const sheet1 = `<?xml version="1.0"?>
<worksheet>
  <sheetData>
    <row r="1">
      <c r="A1" t="s"><v>0</v></c>
      <c r="B1" t="s"><v>1</v></c>
      <c r="C1"><v>3.5</v></c>
    </row>
    <row r="3">
      <c r="A3" s="1"><v>1</v></c>
      <c r="B3" s="2"><v>44927</v></c>
      <c r="C3" t="b"><v>1</v></c>
      <c r="D3" s="3"><v>1</v></c>
    </row>
  </sheetData>
</worksheet>`;

const sheet2 = `<?xml version="1.0"?><worksheet><sheetData></sheetData></worksheet>`;

describe("isSheetPath", () => {
  it("is an xlsx or xlsm name", () => {
    expect(isSheetPath("/tmp/a.xlsx")).toBe(true);
    expect(isSheetPath("/tmp/a.XLSM")).toBe(true);
    expect(isSheetPath("/tmp/a.xls")).toBe(false);
    expect(isSheetPath("/tmp/a.csv")).toBe(false);
  });
});

describe("readSheet", () => {
  it("reads cells, a blank row, dates, and a second sheet", async () => {
    const bytes = zip(
      {
        "xl/workbook.xml": book,
        "xl/_rels/workbook.xml.rels": rels,
        "xl/sharedStrings.xml": strings,
        "xl/styles.xml": styles,
        "xl/worksheets/sheet1.xml": sheet1,
        "xl/worksheets/sheet2.xml": sheet2,
      },
      ["xl/sharedStrings.xml"],
    );
    const got = await readSheet(bytes);
    expect(got.sheets.map((item) => item.name)).toEqual(["평가", "빈칸"]);
    expect(got.sheets[0].rows).toEqual([
      ["이름", "임대호", "3.5"],
      [],
      ["1900-01-01", "2023-01-01", "TRUE", "1"],
    ]);
    expect(got.sheets[0].cut).toBe(false);
    expect(got.sheets[1].rows).toEqual([]);
  });

  it("finds a sheet whose relationship target starts at the package root", async () => {
    const bytes = zip({
      "xl/workbook.xml": `<?xml version="1.0"?><workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="안내" r:id="rId1"/></sheets></workbook>`,
      "xl/_rels/workbook.xml.rels": `<?xml version="1.0"?><Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="/xl/worksheets/sheet1.xml"/></Relationships>`,
      "xl/worksheets/sheet1.xml": `<?xml version="1.0"?><worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>작성안내</t></is></c><c r="E1"/></row></sheetData></worksheet>`,
    });
    const got = await readSheet(bytes);
    expect(got.sheets[0].rows).toEqual([["작성안내"]]);
  });

  it("keeps the cells a merge covers and drops an empty cell past it", async () => {
    const bytes = zip({
      "xl/workbook.xml": `<?xml version="1.0"?><workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="평가" r:id="rId1"/></sheets></workbook>`,
      "xl/_rels/workbook.xml.rels": `<?xml version="1.0"?><Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>`,
      "xl/worksheets/sheet1.xml": `<?xml version="1.0"?><worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>제목</t></is></c><c r="E1"/></row></sheetData><mergeCells><mergeCell ref="A1:C1"/></mergeCells></worksheet>`,
    });
    const got = await readSheet(bytes);
    expect(got.sheets[0].rows).toEqual([["제목", "", ""]]);
    expect(got.sheets[0].merges).toEqual([{ row: 0, col: 0, rows: 1, cols: 3 }]);
  });

  it("reads fill, border, font, alignment, width, and row height", async () => {
    const bytes = zip({
      "xl/workbook.xml": `<?xml version="1.0"?><workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="평가" r:id="rId1"/></sheets></workbook>`,
      "xl/_rels/workbook.xml.rels": `<?xml version="1.0"?><Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>`,
      "xl/theme/theme1.xml": `<?xml version="1.0"?><theme><clrScheme><dk1><sysClr val="windowText" lastClr="000000"/></dk1><lt1><sysClr val="window" lastClr="FFFFFF"/></lt1></clrScheme></theme>`,
      "xl/styles.xml": `<?xml version="1.0"?><styleSheet>
        <fonts>
          <font><name val="맑은 고딕"/><sz val="11"/><color theme="1"/></font>
          <font><b/><name val="맑은 고딕"/><sz val="16"/><color rgb="FF1F3864"/></font>
          <font><i/><u/><name val="맑은 고딕"/><sz val="10"/><color theme="0" tint="-0.5"/></font>
        </fonts>
        <fills>
          <fill><patternFill patternType="none"/></fill>
          <fill><patternFill patternType="solid"><fgColor rgb="FFFFF9DB"/></patternFill></fill>
          <fill><patternFill patternType="solid"><fgColor theme="0" tint="-0.05"/></patternFill></fill>
        </fills>
        <borders>
          <border/>
          <border>
            <left style="thin"><color rgb="FF1F3864"/></left>
            <right style="medium"><color rgb="FF1F3864"/></right>
            <top style="dashed"><color rgb="FF999999"/></top>
            <bottom style="thin"><color rgb="FF1F3864"/></bottom>
          </border>
        </borders>
        <cellXfs>
          <xf fontId="0" fillId="0" borderId="0"/>
          <xf fontId="1" fillId="1" borderId="1" applyAlignment="1"><alignment horizontal="center" vertical="center" wrapText="1" indent="2"/></xf>
          <xf fontId="2" fillId="2" borderId="0"/>
        </cellXfs>
      </styleSheet>`,
      "xl/worksheets/sheet1.xml": `<?xml version="1.0"?><worksheet>
        <cols><col min="1" max="1" width="10"/></cols>
        <sheetData>
          <row r="1" ht="30">
            <c r="A1" s="1" t="inlineStr"><is><t>제목</t></is></c>
            <c r="B1" s="2" t="inlineStr"><is><t>메모</t></is></c>
          </row>
        </sheetData>
      </worksheet>`,
    });
    const got = await readSheet(bytes);
    expect(got.sheets[0].rows).toEqual([["제목", "메모"]]);
    expect(got.sheets[0].widths[0]).toBe(85);
    expect(got.sheets[0].heights[0]).toBe(40);
    expect(got.sheets[0].looks[0][0]).toMatchObject({
      bg: "#fff9db",
      color: "#1f3864",
      bold: true,
      size: 16,
      font: "맑은 고딕",
      align: "center",
      valign: "middle",
      wrap: true,
      indent: 2,
      edge: {
        left: "1px solid #1f3864",
        right: "2px solid #1f3864",
        top: "1px dashed #999999",
        bottom: "1px solid #1f3864",
      },
    });
    expect(got.sheets[0].looks[0][1]).toMatchObject({
      bg: "#f2f2f2",
      color: "#808080",
      italic: true,
      underline: true,
      size: 10,
    });
  });
});

describe("pickSheet", () => {
  const book = (...names: string[]): SheetBook => ({
    sheets: names.map((name) => ({ name, rows: [], looks: [], merges: [], widths: [], heights: [], cut: false })),
  });

  it("is the first sheet when nothing was open, and the same sheet wherever it now sits", () => {
    expect(pickSheet(book("A", "B", "C"), null)).toBe(0);
    expect(pickSheet(book("A", "B", "C"), "B")).toBe(1);
    expect(pickSheet(book("C", "A", "B"), "B")).toBe(2);
  });

  it("is the first sheet when the one that was open is gone or renamed", () => {
    expect(pickSheet(book("A", "C"), "B")).toBe(0);
    expect(pickSheet(book("A", "B2", "C"), "B")).toBe(0);
  });
});
