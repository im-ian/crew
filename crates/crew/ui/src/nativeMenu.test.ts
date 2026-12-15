/**
 * @vitest-environment happy-dom
 */
import { describe, expect, it } from "vitest";
import { copiedBubbleText, installBubbleCopy, keepNativeMenu, selectionEndsOnGap } from "./nativeMenu";

describe("native right click menu", () => {
  it("is kept in a text box and over selected text", () => {
    expect(keepNativeMenu(true, "")).toBe(true);
    expect(keepNativeMenu(false, "hello")).toBe(true);
  });

  it("is dropped everywhere else", () => {
    expect(keepNativeMenu(false, "")).toBe(false);
    expect(keepNativeMenu(false, "  \n")).toBe(false);
  });
});

describe("copying a balloon", () => {
  it("drops only the gap's newline, not the break between paragraphs", () => {
    expect(copiedBubbleText("확인합니다.\n", true)).toBe("확인합니다.");
    expect(copiedBubbleText("첫째\n\n둘째\n", true)).toBe("첫째\n\n둘째");
    expect(copiedBubbleText("확인합니다.", false)).toBe("확인합니다.");
    expect(copiedBubbleText("첫째\n둘째", true)).toBe("첫째\n둘째");
  });

  it("treats a stop on the next balloon's edge as the gap, and a stop on a word as the word", () => {
    document.body.innerHTML =
      '<div class="bubble" id="a"><p id="at">하나</p></div><div class="bubble" id="b"><p id="bt">둘</p></div>';
    const first = document.getElementById("at")!.firstChild!;
    const second = document.getElementById("bt")!.firstChild!;
    const sel = document.getSelection()!;
    sel.setBaseAndExtent(first, 0, second, 0);
    expect(selectionEndsOnGap(sel)).toBe(true);
    // Dragging up stops on the same gap: the end of the range is still that edge.
    sel.setBaseAndExtent(second, 0, first, 1);
    expect(selectionEndsOnGap(sel)).toBe(true);
    sel.setBaseAndExtent(first, 0, first, 2);
    expect(selectionEndsOnGap(sel)).toBe(false);
    sel.setBaseAndExtent(first, 0, document.getElementById("a")!, 1);
    expect(selectionEndsOnGap(sel)).toBe(true);
  });

  it("writes the words without the gap when a balloon is copied, and leaves other text alone", () => {
    document.body.innerHTML = '<div class="bubble"><p id="t">하나\n</p></div>';
    installBubbleCopy(document);
    const text = document.getElementById("t")!.firstChild!;
    const sel = document.getSelection()!;
    sel.setBaseAndExtent(text, 0, document.querySelector(".bubble")!, 1);
    const copied = new ClipboardEvent("copy", { clipboardData: new DataTransfer(), cancelable: true });
    document.dispatchEvent(copied);
    expect(copied.defaultPrevented).toBe(true);
    expect(copied.clipboardData!.getData("text/plain")).toBe("하나");

    document.body.innerHTML = '<div id="note"><p id="n">하나\n</p></div>';
    sel.setBaseAndExtent(document.getElementById("n")!.firstChild!, 0, document.getElementById("note")!, 1);
    const other = new ClipboardEvent("copy", { clipboardData: new DataTransfer(), cancelable: true });
    document.dispatchEvent(other);
    expect(other.defaultPrevented).toBe(false);
  });
});
