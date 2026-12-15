import { isTypingTarget } from "./shortcuts";

// The webview's own right click menu offers Reload, and AutoFill for whatever text box has focus.
// Keep it only where it does text work: in a text box, or over selected text to copy it.
export function keepNativeMenu(typing: boolean, selectedText: string): boolean {
  return typing || selectedText.trim() !== "";
}

export function blockNativeMenu(doc: Document): void {
  doc.addEventListener("contextmenu", (e) => {
    if (e.defaultPrevented) return;
    if (keepNativeMenu(isTypingTarget(e.target), doc.getSelection()?.toString() ?? "")) return;
    e.preventDefault();
  });
}

function nodeElement(node: Node | null): Element | null {
  if (!node) return null;
  return node instanceof Element ? node : node.parentElement;
}

/**
 * A drag that slides off the last line of a balloon lands on the gap before
 * the next one. The words are what was selected; WebKit still copies the gap
 * as a newline on the end. A newline between two paragraphs is in the middle,
 * so it stays.
 */
export function copiedBubbleText(raw: string, selectionEndsOnGap: boolean): string {
  if (!selectionEndsOnGap || !raw.endsWith("\n")) return raw;
  return raw.slice(0, -1);
}

/** The drag stopped on the boundary under a balloon, not on a word. */
export function selectionEndsOnGap(sel: Selection): boolean {
  if (sel.rangeCount !== 1 || sel.isCollapsed) return false;
  const range = sel.getRangeAt(0);
  const startBubble = nodeElement(range.startContainer)?.closest(".bubble");
  const end = range.endContainer;
  const endBubble = nodeElement(end)?.closest(".bubble");
  if (!startBubble || !endBubble) return false;
  if (end instanceof Element) return true;
  if (end.nodeType !== Node.TEXT_NODE || range.endOffset !== 0) return false;
  return endBubble !== startBubble;
}

export function installBubbleCopy(doc: Document): void {
  doc.addEventListener("copy", (e) => {
    const sel = doc.getSelection();
    if (!sel || !selectionEndsOnGap(sel)) return;
    const text = copiedBubbleText(sel.toString(), true);
    if (text === sel.toString()) return;
    e.preventDefault();
    e.clipboardData?.setData("text/plain", text);
  });
}
