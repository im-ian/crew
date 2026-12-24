/**
 * @vitest-environment happy-dom
 */
import { describe, expect, it } from "vitest";
import { isLongPaste, lineCount, LONG_PASTE_CHARS, LONG_PASTE_LINES, pasteAttaches, pastedText, pasteLead, pasteName, secretInPaste } from "./longPaste";

const lines = (n: number) => Array.from({ length: n }, (_, i) => `줄 ${i + 1}`).join("\n");

describe("a long paste", () => {
  it("starts at the letter and line limits", () => {
    expect(isLongPaste("가".repeat(LONG_PASTE_CHARS - 1))).toBe(false);
    expect(isLongPaste("가".repeat(LONG_PASTE_CHARS))).toBe(true);
    expect(isLongPaste(lines(LONG_PASTE_LINES - 1))).toBe(false);
    expect(isLongPaste(lines(LONG_PASTE_LINES))).toBe(true);
  });

  it("does not count blank space around it", () => {
    expect(isLongPaste(lines(3) + "\n".repeat(40))).toBe(false);
    expect(isLongPaste(" ".repeat(2000))).toBe(false);
    expect(lineCount("a\nb\n")).toBe(2);
    expect(lineCount("")).toBe(0);
  });

  it("stays as words for a /command, and a path is not one", () => {
    const long = "가".repeat(2000);
    expect(pasteAttaches(long, "")).toBe(true);
    expect(pasteAttaches(long, "이거 봐 줘 ")).toBe(true);
    expect(pasteAttaches(long, "/goal ")).toBe(false);
    expect(pasteAttaches("/goal " + long, "")).toBe(false);
    expect(pasteAttaches("/Users/me/a.log " + long, "")).toBe(true);
  });

  it("is named by its first line, without marks that break a link", () => {
    expect(pasteName("붙여넣은 글", "\n\n## [회의록] 12월\n본문")).toBe("붙여넣은 글 · 회의록 12월.txt");
    expect(pasteName("붙여넣은 글", "---\n본문")).toBe("붙여넣은 글 · 본문.txt");
    expect(pasteName("붙여넣은 글", "***")).toBe("붙여넣은 글.txt");
    expect(pasteName("붙여넣은 글", "npm run build 실패 로그 (12월 24일 오후)")).toBe("붙여넣은 글 · npm run build 실패 로그.txt");
    expect(pasteName("붙여넣은 글", "가나다라마바 사아자차카타파하거너더러머버")).toBe("붙여넣은 글 · 가나다라마바 사아자차카타파하거너더러머.txt");
    expect(pasteName("붙여넣은 글", "😀".repeat(30))).toBe(`붙여넣은 글 · ${"😀".repeat(20)}.txt`);
    expect(Array.from(pasteLead("가".repeat(100)))).toHaveLength(80);
  });

  it("shows its first line without Markdown marks, and leaves names alone", () => {
    expect(pasteLead("`notes-app`의 **QA 목록**을 정리해 주세요")).toBe("notes-app의 QA 목록을 정리해 주세요");
    expect(pasteLead("> ## 1. _저장_ 버튼")).toBe("1. 저장 버튼");
    expect(pasteLead("[로그인] src/save_file.ts < 2초")).toBe("[로그인] src/save_file.ts < 2초");
    expect(pasteName("붙여넣은 글", "[로그인] src/save.ts")).toBe("붙여넣은 글 · 로그인 src save.ts.txt");
  });

  it("keeps its links' addresses, and every other letter as it was", () => {
    const data = (plain: string, html = "") =>
      ({ getData: (type: string) => (type === "text/html" ? html : plain) }) as unknown as DataTransfer;
    const exact = "`src/a.ts`\r\n\r\n\n  <br> &amp; **굵게**\t한글 \u00a0끝 \n\n";
    expect(pastedText(data(exact, "<p>아무 <b>서식</b></p>"))).toBe(exact);
    expect(lineCount("a\r\nb\r\n")).toBe(2);
    expect(pastedText(data("여기 문서 끝", '여기 <a href="https://example.com/a">문서</a> 끝'))).toBe("여기 [문서](https://example.com/a) 끝");
    expect(pastedText(null)).toBe("");
  });

  it("reads the name of the secret it was refused for", () => {
    expect(secretInPaste("secret-in-text:GITHUB_PW")).toBe("GITHUB_PW");
    expect(secretInPaste(new Error("secret-in-text:GITHUB_PW"))).toBe("GITHUB_PW");
    expect(secretInPaste("disk full")).toBeNull();
  });
});
