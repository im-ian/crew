import { describe, expect, it } from "vitest";
import { chipLabel, fileChipKind, splitChipName } from "./fileChip";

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

describe("chipLabel", () => {
  it("uses the link's words", () => {
    expect(chipLabel("spec.pdf", "/uploads/a-spec_pdf")).toBe("spec.pdf");
    expect(chipLabel(["이슈_", "접수.xlsx"], "/tmp/x")).toBe("이슈_접수.xlsx");
    expect(chipLabel("", "/tmp/notes.md")).toBe("notes.md");
  });
});
