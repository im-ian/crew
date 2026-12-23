// @vitest-environment happy-dom
import { afterEach, describe, expect, it } from "vitest";
import { appendEditorText, serializeEditor, isEditorEmpty } from "./components/mentionEditor";
import {
  htmlLinks,
  linkEl,
  linkMarkdown,
  linkPieces,
  loneAddress,
  pasteLinks,
  pasteSegments,
  safeHref,
  setEditorText,
} from "./inputLinks";

const DOC = "https://docs.google.com/document/d/1x9KqLm2Pq/edit?usp=sharing";
const MAIL_HTML = `<div>1. API 연동 가이드(DB연동) : <a href="${DOC}">문서 링크</a></div><div><a href="https://www.jthefloor.com">https://www.jthefloor.com</a> 도메인을 기준으로</div>`;
const MAIL_PLAIN = "1. API 연동 가이드(DB연동) : 문서 링크\nhttps://www.jthefloor.com 도메인을 기준으로";

describe("which addresses a link may carry", () => {
  it("takes http, https and mailto, and nothing a page could run", () => {
    expect(safeHref(" https://a.com/x?y=1 ")).toBe("https://a.com/x?y=1");
    expect(safeHref("mailto:a@b.co")).toBe("mailto:a@b.co");
    for (const bad of ["javascript:alert(1)", "data:text/html,x", "file:///etc/passwd", "/tmp/a", "a.com", "https://a b.com", "https://a.com/\"x", "", null]) {
      expect(safeHref(bad), String(bad)).toBeNull();
    }
  });

  it("knows a paste that is one address and nothing else", () => {
    expect(loneAddress(" https://a.com/x\n")).toBe("https://a.com/x");
    expect(loneAddress("see https://a.com")).toBeNull();
    expect(loneAddress("https://a.com https://b.com")).toBeNull();
    expect(loneAddress("javascript:alert(1)")).toBeNull();
  });
});

describe("a link as the bubble and the bot read it", () => {
  it("writes [words](address), keeping what would end either part out of the way", () => {
    expect(linkMarkdown("문서 링크", DOC)).toBe(`[문서 링크](${DOC})`);
    expect(linkMarkdown("a [b] c", "https://x.com/a(1)")).toBe("[a \\[b\\] c](https://x.com/a%281%29)");
    expect(linkMarkdown("두 줄\n링크", "https://x.com")).toBe("[두 줄 링크](https://x.com)");
  });

  it("reads its own markdown back, and only links with a safe address", () => {
    const text = `가이드 ${linkMarkdown("a [b]", "https://x.com/a(1)")} 와 [js](javascript:alert(1)) 그리고 [없음]`;
    expect(linkPieces(text)).toEqual([
      { text: "가이드 " },
      { link: { text: "a [b]", href: "https://x.com/a%281%29" } },
      { text: " 와 [js](javascript:alert(1)) 그리고 [없음]" },
    ]);
    expect(linkPieces("그냥 글")).toEqual([{ text: "그냥 글" }]);
  });
});

describe("the links in what was copied", () => {
  it("keeps a link with words and leaves an address that is its own words as typed", () => {
    expect(htmlLinks(MAIL_HTML)).toEqual([{ text: "문서 링크", href: DOC }]);
  });

  it("skips an address a link may not carry, empty words and words that are an address", () => {
    const html = `<a href="javascript:alert(1)">누르세요</a><a href="${DOC}"></a><a href="${DOC}"><img src="x"></a><a href="https://b.com">https://a.com</a><a href="https://c.com">www.c.com</a><a href="https://ok.com"> 좋은  링크 </a>`;
    expect(htmlLinks(html)).toEqual([{ text: "좋은 링크", href: "https://ok.com" }]);
  });

  it("sets each link into the plain text, whose lines and spaces stay as they were", () => {
    expect(pasteSegments(MAIL_PLAIN, MAIL_HTML)).toEqual([
      { text: "1. API 연동 가이드(DB연동) : " },
      { link: { text: "문서 링크", href: DOC } },
      { text: "\nhttps://www.jthefloor.com 도메인을 기준으로" },
    ]);
  });

  it("finds words the source spaced differently, in the order the links came", () => {
    const html = `<a href="https://a.com">첫째  링크</a> 그리고 <a href="https://b.com">둘째 링크</a>`;
    expect(pasteSegments("첫째 링크 그리고 둘째\n링크", html)).toEqual([
      { link: { text: "첫째 링크", href: "https://a.com" } },
      { text: " 그리고 " },
      { link: { text: "둘째 링크", href: "https://b.com" } },
    ]);
  });

  it("gives nothing when no link's words are in the plain text, or there is no link", () => {
    expect(pasteSegments("다른 글", MAIL_HTML)).toBeNull();
    expect(pasteSegments("그냥 글", "<b>그냥 글</b>")).toBeNull();
  });
});

describe("a link in the box", () => {
  afterEach(() => {
    document.body.innerHTML = "";
  });

  const box = () => {
    const el = document.createElement("div");
    el.contentEditable = "true";
    document.body.append(el);
    return el;
  };
  const select = (node: Node, from: number, to: number) => {
    const r = document.createRange();
    r.setStart(node, from);
    r.setEnd(node, to);
    const sel = document.getSelection()!;
    sel.removeAllRanges();
    sel.addRange(r);
  };
  const caretAt = (node: Node, at: number) => select(node, at, at);
  const data = (plain: string, html = "") => ({ getData: (t: string) => (t === "text/plain" ? plain : t === "text/html" ? html : "") }) as DataTransfer;

  it("goes out as markdown beside the words around it, and is not an empty box", () => {
    const el = box();
    setEditorText(el, `먼저 ${linkMarkdown("가이드", DOC)} 읽어 주세요\n다음 줄`);
    expect(el.querySelector<HTMLElement>("[data-link]")?.dataset.link).toBe(DOC);
    expect(el.querySelector("[data-link]")?.textContent).toBe("가이드");
    expect(el.querySelector("[data-link]")?.getAttribute("contenteditable")).toBe("false");
    expect(serializeEditor(el)).toBe(`먼저 [가이드](${DOC}) 읽어 주세요\n다음 줄`);
    const only = box();
    only.append(linkEl("가이드", DOC));
    expect(isEditorEmpty(only)).toBe(false);
  });

  it("keeps the links of a mail pasted in, and the bare address as it was", () => {
    const el = box();
    const text = document.createTextNode("");
    el.append(text);
    caretAt(text, 0);
    let inputs = 0;
    el.addEventListener("input", () => inputs++);
    expect(pasteLinks(el, data(MAIL_PLAIN, MAIL_HTML))).toBe(true);
    expect(inputs).toBe(1);
    expect(el.querySelectorAll("[data-link]")).toHaveLength(1);
    expect(serializeEditor(el)).toBe(`1. API 연동 가이드(DB연동) : [문서 링크](${DOC})\nhttps://www.jthefloor.com 도메인을 기준으로`);
  });

  it("leaves a paste without a link to plain text", () => {
    const el = box();
    const text = document.createTextNode("안녕");
    el.append(text);
    caretAt(text, 2);
    expect(pasteLinks(el, data("그냥 글", "<b>그냥 글</b>"))).toBe(false);
    expect(pasteLinks(el, data("https://a.com"))).toBe(false);
    expect(serializeEditor(el)).toBe("안녕");
  });

  it("links the selected words with the address pasted over them", () => {
    const el = box();
    const text = document.createTextNode("먼저 가이드 문서 읽어 주세요");
    el.append(text);
    select(text, 3, 9);
    expect(pasteLinks(el, data(" https://docs.example.com/guide\n"))).toBe(true);
    expect(serializeEditor(el)).toBe("먼저 [가이드 문서](https://docs.example.com/guide) 읽어 주세요");
  });

  it("keeps the spaces at the ends of the selection outside the link", () => {
    const el = box();
    const text = document.createTextNode("먼저 가이드 문서 읽어");
    el.append(text);
    select(text, 2, 9);
    expect(pasteLinks(el, data("https://a.com"))).toBe(true);
    expect(serializeEditor(el)).toBe("먼저 [가이드 문서](https://a.com) 읽어");
  });

  it("does not link a selection that is no line of plain words, or an address that is not one", () => {
    const el = box();
    const text = document.createTextNode("한 줄\n두 줄");
    el.append(text);
    select(text, 0, 5);
    expect(pasteLinks(el, data("https://a.com"))).toBe(false);
    select(text, 0, 1);
    expect(pasteLinks(el, data("javascript:alert(1)"))).toBe(false);
    expect(pasteLinks(el, data("https://a.com 와 글"))).toBe(false);
    caretAt(text, 1);
    expect(pasteLinks(el, data("https://a.com"))).toBe(false);
    expect(serializeEditor(el)).toBe("한 줄\n두 줄");
  });

  it("does not link a selection that holds a chip or a link already", () => {
    const el = box();
    const a = document.createTextNode("앞 ");
    const chip = document.createElement("span");
    chip.dataset.mention = "dev";
    chip.textContent = "개발자";
    const b = document.createTextNode(" 뒤");
    el.append(a, chip, b);
    const r = document.createRange();
    r.setStart(a, 0);
    r.setEnd(b, 2);
    const sel = document.getSelection()!;
    sel.removeAllRanges();
    sel.addRange(r);
    expect(pasteLinks(el, data("https://a.com"))).toBe(false);
  });
});

describe("appendEditorText", () => {
  it("keeps a mention chip and puts the new sentence on the next line", () => {
    const el = document.createElement("div");
    document.body.append(el);
    el.append("쓰던 ");
    const chip = document.createElement("span");
    chip.dataset.mention = "guwon";
    chip.textContent = "구원";
    el.append(chip);
    appendEditorText(el, "이 부분을 쉽게 설명해 줘.");
    expect(el.querySelector("[data-mention='guwon']")?.textContent).toBe("구원");
    expect(serializeEditor(el)).toBe("쓰던 @guwon\n이 부분을 쉽게 설명해 줘.");
    const empty = document.createElement("div");
    appendEditorText(empty, "한 줄");
    expect(serializeEditor(empty)).toBe("한 줄");
  });
});
