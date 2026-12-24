/**
 * @vitest-environment happy-dom
 */
import { afterEach, describe, expect, it, vi } from "vitest";
import { paneBox, placeBar, placePhone, readSelection, type Box } from "./selectQuote";

function mount(html: string) {
  document.body.innerHTML = html;
}

function textOf(selector: string): Text {
  const node = document.querySelector(selector)?.firstChild;
  if (!(node instanceof Text)) throw new Error("no text in " + selector);
  return node;
}

function select(start: Node, startAt: number, end: Node = start, endAt = startAt) {
  const range = document.createRange();
  range.setStart(start, startAt);
  range.setEnd(end, endAt);
  const sel = document.getSelection();
  if (!sel) throw new Error("no selection");
  sel.removeAllRanges();
  sel.addRange(range);
  return sel;
}

const CHAT = (body: string) => `<div class="chat-split" data-open="0"><section data-slot="0"><div class="thread">${body}</div></section></div>`;

describe("readSelection", () => {
  it("offers reply and explain for a bot message, and keeps code marks", () => {
    mount(CHAT(`<div class="row them" data-msg-id="m1" data-reply-from="bot" data-reply-who="구원"><div class="bubble">const a = b_c * #not</div></div>`));
    const node = textOf(".bubble");
    const read = readSelection(select(node, 0, node, node.data.length));
    expect(read).toEqual({
      text: "const a = b_c * #not",
      reply: { id: "m1", from: "bot", who: "구원" },
      explain: true,
      cross: false,
    });
  });

  it("drops the time and the blank line between messages, and then only copies", () => {
    mount(CHAT(`
      <div class="row them" data-msg-id="a" data-reply-from="bot" data-reply-who="구원"><p class="bubble">첫 문장</p></div>
      <time class="msg-time">오후 3:25</time>
      <div class="row me" data-msg-id="b" data-reply-from="user" data-reply-who="나"><p class="bubble">내 말</p></div>
    `));
    const a = textOf("[data-msg-id='a'] .bubble");
    const b = textOf("[data-msg-id='b'] .bubble");
    const read = readSelection(select(a, 0, b, b.data.length));
    expect(read?.text).toBe("첫 문장\n내 말");
    expect(read?.text).not.toContain("오후");
    expect(read?.reply).toBeNull();
    expect(read?.explain).toBe(false);
    expect(read?.cross).toBe(true);
  });

  it("leaves explain off on my own message", () => {
    mount(CHAT(`<div class="row me" data-msg-id="u" data-reply-from="user" data-reply-who="나"><div class="bubble">고쳐 줘</div></div>`));
    const node = textOf(".bubble");
    const read = readSelection(select(node, 0, node, node.data.length));
    expect(read?.explain).toBe(false);
    expect(read?.reply?.from).toBe("user");
  });

  it("copies only while the bubble is still being written", () => {
    mount(CHAT(`<div class="row them" data-msg-id="m" data-reply-from="bot" data-reply-who="구원"><div class="bubble streaming">아직</div></div>`));
    const node = textOf(".bubble");
    const read = readSelection(select(node, 0, node, node.data.length));
    expect(read?.text).toBe("아직");
    expect(read?.reply).toBeNull();
    expect(read?.cross).toBe(false);
  });

  it("stays quiet for whitespace, a choice button, the composer, and text outside the chat", () => {
    mount(CHAT(`
      <div class="row them" data-msg-id="m" data-reply-from="bot" data-reply-who="구원">
        <div class="choice-title">질문</div>
        <div class="choice-hint">설명 글</div>
        <button class="choice-option">고르기</button>
        <div class="bubble">   </div>
      </div>
    `) + `<form class="composer"><div class="composer-input">입력</div></form><p class="outside">밖</p>`);
    const blank = textOf(".bubble");
    expect(readSelection(select(blank, 0, blank, blank.data.length))).toBeNull();
    const option = textOf(".choice-option");
    expect(readSelection(select(option, 0, option, option.data.length))).toBeNull();
    const field = textOf(".composer-input");
    expect(readSelection(select(field, 0, field, field.data.length))).toBeNull();
    const outside = textOf(".outside");
    expect(readSelection(select(outside, 0, outside, outside.data.length))).toBeNull();
    const title = textOf(".choice-title");
    expect(readSelection(select(title, 0, title, title.data.length))?.reply?.id).toBe("m");
    const hint = textOf(".choice-hint");
    expect(readSelection(select(hint, 0, hint, hint.data.length))?.explain).toBe(true);
  });

  it("keeps a line break inside one message, including a blank line of code", () => {
    mount(CHAT(`<div class="row them" data-msg-id="m" data-reply-from="bot" data-reply-who="구원"><pre class="bubble">alpha\n\nbeta 👩‍💻</pre></div>`));
    const node = textOf("pre");
    const read = readSelection(select(node, 0, node, node.data.length));
    expect(read?.text).toBe("alpha\n\nbeta 👩‍💻");
    expect(read?.reply).not.toBeNull();
  });

  it("keeps each cell of a table", () => {
    mount(CHAT(`<div class="row them" data-msg-id="m" data-reply-from="bot" data-reply-who="구원"><table class="bubble"><tr><td>가</td><td>나</td></tr><tr><td>다</td><td>👩‍💻</td></tr></table></div>`));
    const start = textOf("td");
    const cells = document.querySelectorAll("td");
    const end = cells[cells.length - 1].firstChild as Text;
    const read = readSelection(select(start, 0, end, end.data.length));
    expect(read?.text).toBe("가\t나\n다\t👩‍💻");
    expect(read?.reply).not.toBeNull();
  });

  it("does not promise a reply from a pane that cannot reply", () => {
    mount(`
      <div class="chat-split" data-open="0">
        <section data-slot="1"><div class="thread">
          <div class="row them" data-msg-id="a" data-reply-from="bot" data-reply-who="구원"><div class="bubble">옆</div></div>
          <div class="row them" data-msg-id="b" data-reply-from="bot" data-reply-who="구원"><div class="bubble">칸</div></div>
        </div></section>
      </div>
    `);
    const a = textOf("[data-msg-id='a'] .bubble");
    const b = textOf("[data-msg-id='b'] .bubble");
    const read = readSelection(select(a, 0, b, b.data.length));
    expect(read?.text).toBe("옆\n칸");
    expect(read?.reply).toBeNull();
    expect(read?.cross).toBe(false);
  });

  it("does not reply from the other half of a split or from a side chat", () => {
    mount(`
      <div class="chat-split" data-open="0">
        <section data-slot="1"><div class="thread"><div class="row them" data-msg-id="x" data-reply-from="bot" data-reply-who="구원"><div class="bubble">옆</div></div></div></section>
      </div>
      <div class="thread peek-thread"><div class="row them" data-msg-id="p" data-reply-from="bot" data-reply-who="구원"><div class="bubble">엿보기</div></div></div>
    `);
    const side = textOf("section .bubble");
    expect(readSelection(select(side, 0, side, side.data.length))?.reply).toBeNull();
    const peek = textOf(".peek-thread .bubble");
    expect(readSelection(select(peek, 0, peek, peek.data.length))?.reply).toBeNull();
    expect(readSelection(select(peek, 0, peek, peek.data.length))?.text).toBe("엿보기");
  });
});

function asRect(box: Box): DOMRect {
  return {
    ...box,
    x: box.left,
    y: box.top,
    width: box.right - box.left,
    height: box.bottom - box.top,
    toJSON() {},
  } as DOMRect;
}

function setBox(el: Element, box: Box) {
  vi.spyOn(el, "getBoundingClientRect").mockReturnValue(asRect(box));
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("paneBox", () => {
  const threadBox: Box = { left: 240, top: 88, right: 900, bottom: 640 };
  const none: Box = { left: 0, top: 0, right: 0, bottom: 0 };

  it("uses the thread when the slot has no box", () => {
    mount(`<section data-slot="0"><header></header><div class="thread-wrap"><div class="thread"><div class="bubble">글</div></div></div></section>`);
    const slot = document.querySelector("section") as HTMLElement;
    const thread = document.querySelector(".thread") as HTMLElement;
    const head = document.querySelector("header") as HTMLElement;
    setBox(slot, none);
    setBox(thread, threadBox);
    setBox(head, { left: 240, top: 40, right: 900, bottom: 80 });
    expect(paneBox(document.querySelector(".bubble"))).toEqual(threadBox);
  });

  it("keeps a split slot that has a box", () => {
    mount(`<section data-slot="0"><header></header><div class="thread-wrap"><div class="thread"><div class="bubble">글</div></div></div></section>`);
    const slotBox: Box = { left: 100, top: 40, right: 500, bottom: 600 };
    setBox(document.querySelector("section") as HTMLElement, slotBox);
    setBox(document.querySelector(".thread") as HTMLElement, { left: 100, top: 100, right: 500, bottom: 600 });
    expect(paneBox(document.querySelector(".bubble"))).toEqual(slotBox);
  });

  it("keeps a split pane's top under its header, so a top line gets the bar below it", () => {
    mount(`<section data-slot="0"><header></header><div class="thread-wrap"><div class="thread"><div class="bubble">글</div></div></div></section>`);
    setBox(document.querySelector("section") as HTMLElement, { left: 100, top: 28, right: 500, bottom: 600 });
    setBox(document.querySelector("header") as HTMLElement, { left: 100, top: 28, right: 500, bottom: 60 });
    const pane = paneBox(document.querySelector(".bubble"));
    expect(pane).toEqual({ left: 100, top: 60, right: 500, bottom: 600 });
    const bar = placeBar({ left: 200, top: 99, right: 240, bottom: 119 }, pane, { width: 80, height: 36 });
    expect(bar).toMatchObject({ top: 127, below: true });
  });

  it("skips a contents slot even when the engine reports a box", () => {
    mount(`<section data-slot="0"><div class="thread-wrap"><div class="thread"><div class="bubble">글</div></div></div></section>`);
    const slot = document.querySelector("section") as HTMLElement;
    setBox(slot, { left: 0, top: 0, right: 1200, bottom: 800 });
    setBox(document.querySelector(".thread") as HTMLElement, threadBox);
    vi.spyOn(window, "getComputedStyle").mockImplementation((el) => {
      return { display: el === slot ? "contents" : "block" } as CSSStyleDeclaration;
    });
    expect(paneBox(document.querySelector(".bubble"))).toEqual(threadBox);
  });

  it("uses the nearest ancestor with a box, and stays under the header", () => {
    mount(`<main><section data-slot="0"><header></header><div class="thread-wrap"><div class="thread"><div class="bubble">글</div></div></div></section></main>`);
    const main = document.querySelector("main") as HTMLElement;
    setBox(document.querySelector("section") as HTMLElement, none);
    setBox(document.querySelector(".thread-wrap") as HTMLElement, none);
    setBox(document.querySelector(".thread") as HTMLElement, none);
    setBox(main, { left: 200, top: 0, right: 1000, bottom: 700 });
    setBox(document.querySelector("header") as HTMLElement, { left: 200, top: 28, right: 1000, bottom: 72 });
    expect(paneBox(document.querySelector(".bubble"))).toEqual({ left: 200, top: 72, right: 1000, bottom: 700 });
  });
});

describe("placeBar", () => {
  const pane = { left: 100, top: 40, right: 500, bottom: 600 };
  const bar = { width: 180, height: 36 };

  it("sits above the selection and moves inside the pane", () => {
    const over = placeBar({ left: 200, top: 120, right: 280, bottom: 140 }, pane, bar);
    expect(over.below).toBe(false);
    expect(over.top).toBe(120 - 8 - 36);
    expect(over.left).toBeGreaterThanOrEqual(pane.left);
    const edge = placeBar({ left: 460, top: 120, right: 490, bottom: 140 }, pane, bar);
    expect(edge.left + bar.width).toBeLessThanOrEqual(pane.right - 8);
    const low = placeBar({ left: 200, top: 48, right: 280, bottom: 70 }, pane, bar);
    expect(low.below).toBe(true);
    expect(low.top).toBeGreaterThanOrEqual(70);
    const wide = placeBar({ left: 120, top: 120, right: 200, bottom: 140 }, pane, { width: 500, height: 36 });
    const room = pane.right - pane.left - 16;
    expect(wide.left).toBe(pane.left + 8);
    expect(wide.left + room).toBeLessThanOrEqual(pane.right - 8);
  });

  it("puts phone buttons above the composer, inside the screen", () => {
    const at = placePhone({ left: 14, top: 700, right: 376, bottom: 760 }, { width: 240, height: 40 }, 390);
    expect(at.top).toBe(700 - 40 - 6);
    expect(at.left).toBe(26);
    const wide = placePhone({ left: 8, top: 400, right: 312, bottom: 460 }, { width: 400, height: 40 }, 320);
    expect(wide.left).toBe(8);
    expect(wide.left + 400).toBeGreaterThan(320);
  });
});
