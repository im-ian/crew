import { describe, expect, it } from "vitest";
import { chipLabel, fileChipKind, fitStem, graphemes, splitChipName } from "./fileChip";

describe("splitChipName", () => {
  it("keeps a short name whole and the extension apart", () => {
    expect(splitChipName("견적서.pdf")).toEqual({ stem: "견적서", tail: "", ext: ".pdf" });
    expect(splitChipName("티켓_정리.csv")).toEqual({ stem: "티켓_정리", tail: "", ext: ".csv" });
  });

  it("leaves the last 8 characters and the extension, with no gap", () => {
    const name = "이슈_접수_구매팀 2차 20261223.xlsx";
    const parts = splitChipName(name);
    expect(parts).toEqual({ stem: "이슈_접수_구매팀 2차 ", tail: "20261223", ext: ".xlsx" });
    expect(parts.stem + parts.tail + parts.ext).toBe(name);
    const long = "2026년_하반기_구매팀_이슈_접수_및_처리_현황_정리본_최종_검토용_수정3차_20261223.xlsx";
    const cut = splitChipName(long);
    expect(cut.tail).toBe("20261223");
    expect(cut.ext).toBe(".xlsx");
    expect(cut.stem + cut.tail + cut.ext).toBe(long);
    expect(cut.stem.endsWith("_")).toBe(true);
  });
});

describe("fileChipKind", () => {
  it("reads the link text before the saved name", () => {
    expect(fileChipKind("견적서.pdf", "/uploads/a-quote_png")).toBe("text");
    expect(fileChipKind("표.xlsx", "/uploads/a-sheet_png")).toBe("sheet");
    expect(fileChipKind("표.csv", null)).toBe("sheet");
    expect(fileChipKind("화면 캡처.zip", "/tmp/a.bin")).toBe("archive");
    expect(fileChipKind("로고.png", "/uploads/a-image_pdf")).toBe("image");
    expect(fileChipKind("main.ts", "/tmp/main.ts")).toBe("code");
    expect(fileChipKind("설계 문서.md", "/tmp/설계 문서.md")).toBe("text");
  });

  it("uses the saved extension only when the link text has none", () => {
    expect(fileChipKind("spec", "/uploads/a-spec_pdf")).toBe("text");
    expect(fileChipKind("shot", "/uploads/a-shot_png")).toBe("image");
    expect(fileChipKind("logs", "/var/log/")).toBe("folder");
    expect(fileChipKind("Makefile", "/tmp/Makefile")).toBe("code");
  });
});

describe("fitStem", () => {
  const width = (sample: string) => graphemes(sample).length * 10;

  it("keeps every grapheme that fits and drops the one that does not", () => {
    expect(fitStem("abcdef", 25, width)).toEqual({ text: "ab", width: 20 });
    expect(fitStem("abcdef", 30, width)).toEqual({ text: "abc", width: 30 });
    expect(fitStem("abcdef", 10, width)).toEqual({ text: "a", width: 10 });
    expect(fitStem("abcdef", 9, width)).toEqual({ text: "", width: 0 });
    expect(fitStem("abcdef", 0, width)).toEqual({ text: "", width: 0 });
  });

  it("keeps a space on the cut when that space fits", () => {
    expect(fitStem("ab c", 30, width)).toEqual({ text: "ab ", width: 30 });
    expect(fitStem("ab c", 25, width)).toEqual({ text: "ab", width: 20 });
  });

  it("does not split an emoji or a joined sequence", () => {
    const tech = "👩‍💻";
    expect([...tech].length).toBeGreaterThan(1);
    expect(fitStem(`a${tech}b`, 15, width)).toEqual({ text: "a", width: 10 });
    expect(fitStem(`a${tech}b`, 25, width).text).toBe(`a${tech}`);
    const thumbs = "👍";
    expect(fitStem(`a${thumbs}b`, 15, width).text).toBe("a");
    expect(fitStem(`a${thumbs}b`, 25, width).text).toBe(`a${thumbs}`);
  });
});

describe("chipLabel", () => {
  it("uses the link's words", () => {
    expect(chipLabel("spec.pdf", "/uploads/a-spec_pdf")).toBe("spec.pdf");
    expect(chipLabel(["이슈_", "접수.xlsx"], "/tmp/x")).toBe("이슈_접수.xlsx");
    expect(chipLabel("", "/tmp/notes.md")).toBe("notes.md");
  });
});
