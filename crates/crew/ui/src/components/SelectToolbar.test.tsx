/**
 * @vitest-environment happy-dom
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { MOBILE_QUERY } from "../mobile";
import type { ComposerHandle } from "./Composer";
import { SelectToolbar } from "./SelectToolbar";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
const calls: { reply?: unknown; extra?: string } = {};

function composer(): ComposerHandle {
  return {
    focus() {},
    attach() {},
    attachPaths() {},
    forward() {},
    replyTo(target) {
      calls.reply = target;
    },
    appendText(extra) {
      calls.extra = extra;
    },
    edit() {},
  };
}

function screen(phone: boolean) {
  window.matchMedia = ((query: string) => ({
    matches: phone && query === MOBILE_QUERY,
    media: query,
    addEventListener() {},
    removeEventListener() {},
  })) as unknown as typeof window.matchMedia;
}

async function render(phone = false, typeToQuote = false) {
  screen(phone);
  const host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  const ref = { current: composer() };
  await act(async () => {
    root?.render(<SelectToolbar composerRef={ref} typeToQuote={typeToQuote} /> as ReactNode);
  });
  return ref;
}

function bubble(text: string, opts: { id?: string; me?: boolean; streaming?: boolean } = {}) {
  const row = document.createElement("div");
  row.className = "row " + (opts.me ? "me" : "them");
  row.dataset.msgId = opts.id ?? "m1";
  row.dataset.replyFrom = opts.me ? "user" : "bot";
  row.dataset.replyWho = opts.me ? "나" : "구원";
  const bubble = document.createElement("div");
  bubble.className = "bubble" + (opts.streaming ? " streaming" : "");
  bubble.textContent = text;
  row.append(bubble);
  return row;
}

function chat() {
  document.body.innerHTML = "";
  const split = document.createElement("div");
  split.className = "chat-split";
  split.dataset.open = "0";
  const section = document.createElement("section");
  section.dataset.slot = "0";
  const thread = document.createElement("div");
  thread.className = "thread";
  const first = bubble("첫 문장입니다");
  const time = document.createElement("time");
  time.className = "msg-time";
  time.textContent = "오후 3:25";
  const second = bubble("내 말", { id: "m2", me: true });
  thread.append(first, time, second);
  section.append(thread);
  const form = document.createElement("form");
  form.className = "composer";
  const box = document.createElement("div");
  box.className = "composer-box";
  const row = document.createElement("div");
  row.className = "composer-row";
  box.append(row);
  form.append(box);
  split.append(section, form);
  document.body.append(split);
  return { first: first.querySelector(".bubble") as HTMLElement, second: second.querySelector(".bubble") as HTMLElement };
}

async function selectAll(el: HTMLElement) {
  const node = el.firstChild;
  if (!(node instanceof Text)) throw new Error("no text");
  const range = document.createRange();
  range.setStart(node, 0);
  range.setEnd(node, node.data.length);
  const sel = document.getSelection();
  await act(async () => {
    sel?.removeAllRanges();
    sel?.addRange(range);
  });
}

async function drag(el: HTMLElement) {
  await act(async () => {
    el.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, pointerType: "mouse" }));
    document.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, pointerType: "mouse" }));
    await Promise.resolve();
  });
}

const writeText = vi.fn(async () => undefined);

beforeEach(() => {
  calls.reply = undefined;
  calls.extra = undefined;
  writeText.mockClear();
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
});

afterEach(async () => {
  await act(async () => root?.unmount());
  root = null;
  document.body.innerHTML = "";
});

describe("SelectToolbar", () => {
  it("waits until the pointer is up, then offers reply, explain, and copy", async () => {
    const { first } = chat();
    await render();
    await selectAll(first);
    await act(async () => {
      first.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, pointerType: "mouse" }));
    });
    expect(document.querySelector(".select-toolbar:not([hidden])")).toBeNull();
    await drag(first);
    const bar = document.querySelector(".select-toolbar");
    expect(bar?.textContent).toContain("답장");
    expect(bar?.textContent).toContain("설명 부탁하기");
    expect(bar?.textContent).toContain("복사");
    expect(bar?.querySelector(".select-btn svg")).toBeTruthy();
  });

  it("does not open for whitespace", async () => {
    const { first } = chat();
    first.textContent = "   ";
    await render();
    await selectAll(first);
    await drag(first);
    expect(document.querySelector(".select-toolbar")).toBeNull();
  });

  it("closes on Escape and leaves the selection, without another Escape handler running", async () => {
    const { first } = chat();
    await render();
    await selectAll(first);
    await drag(first);
    const seen: string[] = [];
    const later = () => seen.push("later");
    window.addEventListener("keydown", later, true);
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    });
    window.removeEventListener("keydown", later, true);
    expect(document.querySelector(".select-toolbar")).toBeNull();
    expect(document.getSelection()?.toString()).toBe("첫 문장입니다");
    expect(seen).toEqual([]);
  });

  it("closes when the press is outside the chat selection", async () => {
    const { first } = chat();
    await render();
    await selectAll(first);
    await drag(first);
    const outside = document.querySelector(".composer-row") as HTMLElement;
    await act(async () => {
      outside.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, pointerType: "mouse" }));
    });
    expect(document.querySelector(".select-toolbar")).toBeNull();
  });

  it("copies the words without the clock, and explains without sending", async () => {
    const { first, second } = chat();
    await render();
    await selectAll(first);
    await drag(first);
    await act(async () => {
      (document.querySelectorAll(".select-btn")[2] as HTMLButtonElement).click();
    });
    expect(writeText).toHaveBeenCalledWith("첫 문장입니다");
    const start = first.firstChild as Text;
    const end = second.firstChild as Text;
    const range = document.createRange();
    range.setStart(start, 0);
    range.setEnd(end, end.data.length);
    const sel = document.getSelection();
    await act(async () => {
      sel?.removeAllRanges();
      sel?.addRange(range);
    });
    await drag(second);
    expect(document.querySelector(".select-note")?.textContent).toBe("답장은 한 말풍선 안에서 고르면 할 수 있어요.");
    expect(document.querySelectorAll(".select-btn")).toHaveLength(1);
    await selectAll(first);
    await drag(first);
    await act(async () => {
      (document.querySelectorAll(".select-btn")[1] as HTMLButtonElement).click();
    });
    expect(calls.reply).toMatchObject({ id: "m1", from: "bot", partial: true, text: "첫 문장입니다" });
    expect(calls.extra).toBe("이 부분을 쉽게 설명해 줘.");
  });

  it("hides explain on my message and reply while a bot is still writing", async () => {
    const { first } = chat();
    await render();
    const mine = document.querySelector("[data-msg-id='m2'] .bubble") as HTMLElement;
    await selectAll(mine);
    await drag(mine);
    const labels = [...document.querySelectorAll(".select-btn")].map((b) => b.textContent);
    expect(labels.join(" ")).not.toContain("설명");
    expect(labels.join(" ")).toContain("답장");
    first.classList.add("streaming");
    await selectAll(first);
    await drag(first);
    expect([...document.querySelectorAll(".select-btn")].map((b) => b.textContent).join(" ")).toBe("복사");
  });

  it("hides while the thread scrolls and comes back when the words are still in view", async () => {
    const { first } = chat();
    await render();
    await selectAll(first);
    await drag(first);
    const rects = [{ left: 20, top: 40, right: 80, bottom: 60, width: 60, height: 20 }];
    vi.spyOn(Range.prototype, "getClientRects").mockReturnValue(rects as unknown as DOMRectList);
    const thread = document.querySelector(".thread") as HTMLElement;
    vi.spyOn(thread, "getBoundingClientRect").mockReturnValue({ left: 0, top: 0, right: 400, bottom: 300, width: 400, height: 300 } as DOMRect);
    await act(async () => {
      thread.dispatchEvent(new Event("scroll", { bubbles: true }));
    });
    expect(document.querySelector(".select-toolbar")).toHaveProperty("hidden", true);
    await act(async () => {
      await new Promise((r) => setTimeout(r, 160));
    });
    expect(document.querySelector(".select-toolbar")?.hasAttribute("hidden")).toBe(false);
  });

  it("moves with the arrow keys and does not stretch phone buttons", async () => {
    const css = readFileSync(resolve(__dirname, "../styles.css"), "utf8");
    const phone = css.slice(css.indexOf(".select-toolbar.is-phone .select-btn {"));
    expect(phone).toContain("flex: 0 0 auto");
    expect(phone).toContain("height: 40px");
    expect(phone.slice(0, phone.indexOf(".select-btn::before"))).not.toContain("flex: 1");
    const { first } = chat();
    await render(true);
    await selectAll(first);
    await drag(first);
    expect(document.querySelector(".select-toolbar")?.classList.contains("is-phone")).toBe(true);
    const buttons = [...document.querySelectorAll<HTMLButtonElement>(".select-btn")];
    buttons[0].focus();
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    });
    expect(document.activeElement).toBe(buttons[1]);
  });

  it("stays over the words when the slot box is empty", async () => {
    // An unsplit slot is display:contents, so its box is 0×0. happy-dom
    // reports every box as 0, so the slot and the thread are set by hand.
    const { first } = chat();
    const section = document.querySelector("section[data-slot]") as HTMLElement;
    const thread = document.querySelector(".thread") as HTMLElement;
    const slot = { left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0, x: 0, y: 0, toJSON() {} } as DOMRect;
    const pane = { left: 240, top: 88, right: 900, bottom: 640, width: 660, height: 552, x: 240, y: 88, toJSON() {} } as DOMRect;
    const words = { left: 400, top: 200, right: 520, bottom: 220, width: 120, height: 20, x: 400, y: 200, toJSON() {} } as DOMRect;
    vi.spyOn(section, "getBoundingClientRect").mockReturnValue(slot);
    vi.spyOn(thread, "getBoundingClientRect").mockReturnValue(pane);
    vi.spyOn(Range.prototype, "getClientRects").mockReturnValue([words] as unknown as DOMRectList);
    vi.spyOn(Range.prototype, "getBoundingClientRect").mockReturnValue(words);
    const widthDesc = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetWidth");
    const heightDesc = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetHeight");
    Object.defineProperty(HTMLElement.prototype, "offsetWidth", {
      configurable: true,
      get() {
        return (this as HTMLElement).classList.contains("select-toolbar") ? 180 : 0;
      },
    });
    Object.defineProperty(HTMLElement.prototype, "offsetHeight", {
      configurable: true,
      get() {
        return (this as HTMLElement).classList.contains("select-toolbar") ? 36 : 0;
      },
    });
    try {
      await render();
      await selectAll(first);
      await drag(first);
      const bar = document.querySelector(".select-toolbar") as HTMLElement;
      const left = parseFloat(bar.style.left);
      const width = bar.offsetWidth;
      // Centered on the selection, and inside the thread. A 0×0 slot clamps left to 8.
      expect(left).toBe((words.left + words.right) / 2 - width / 2);
      expect(left).toBeGreaterThanOrEqual(pane.left + 8);
      expect(left + width).toBeLessThanOrEqual(pane.right - 8);
      expect(parseFloat(bar.style.top)).toBe(words.top - 8 - bar.offsetHeight);
      expect(bar.style.maxWidth).toBe(`${pane.width - 16}px`);
    } finally {
      if (widthDesc) Object.defineProperty(HTMLElement.prototype, "offsetWidth", widthDesc);
      if (heightDesc) Object.defineProperty(HTMLElement.prototype, "offsetHeight", heightDesc);
      vi.restoreAllMocks();
    }
  });

  async function press(el: EventTarget, type: string, pointerType = "touch") {
    await act(async () => {
      el.dispatchEvent(new PointerEvent(type, { bubbles: true, pointerType }));
      await Promise.resolve();
    });
  }
  const frame = () => act(async () => void (await new Promise((r) => requestAnimationFrame(r))));
  const shown = () => document.querySelector(".select-toolbar:not([hidden])");

  it("offers the words on a phone before the finger lifts, and follows the range", async () => {
    const { first, second } = chat();
    await render(true);
    await press(first, "pointerdown");
    await selectAll(first);
    await frame();
    const bar = shown();
    expect(bar?.textContent).toContain("답장");
    await press(first, "pointerdown");
    // A handle moves one end. The selection is never empty on the way.
    await act(async () => {
      document.getSelection()?.setBaseAndExtent(first.firstChild as Text, 0, second.firstChild as Text, 2);
    });
    await frame();
    expect(shown()).toBe(bar);
    expect(bar?.querySelector(".select-note")).not.toBeNull();
  });

  it("does not show for a touch or a scroll with nothing selected", async () => {
    const { first } = chat();
    await render(true);
    await press(first, "pointerdown");
    await act(async () => {
      document.querySelector(".thread")!.dispatchEvent(new Event("scroll"));
    });
    await press(first, "pointercancel");
    await frame();
    expect(shown()).toBeNull();
  });

  it("stays up on a phone while the thread moves, and hides once the words leave", async () => {
    const { first } = chat();
    await render(true);
    await selectAll(first);
    await frame();
    const rects = [{ left: 20, top: 40, right: 80, bottom: 60, width: 60, height: 20 }];
    const read = vi.spyOn(Range.prototype, "getClientRects").mockReturnValue(rects as unknown as DOMRectList);
    const thread = document.querySelector(".thread") as HTMLElement;
    vi.spyOn(thread, "getBoundingClientRect").mockReturnValue({ left: 0, top: 0, right: 400, bottom: 300, width: 400, height: 300 } as DOMRect);
    const scroll = () => act(async () => void thread.dispatchEvent(new Event("scroll")));
    await scroll();
    expect(shown()).not.toBeNull();
    read.mockReturnValue([] as unknown as DOMRectList);
    await scroll();
    expect(shown()).toBeNull();
    vi.restoreAllMocks();
  });

  it("does not stay waiting after a touch is cancelled", async () => {
    const { first } = chat();
    await render();
    await press(first, "pointerdown");
    await selectAll(first);
    expect(shown()).toBeNull();
    await press(first, "pointercancel");
    expect(shown()?.textContent).toContain("답장");
  });

  it("does not flash the bar when a cancelled touch turns into a scroll", async () => {
    const { first } = chat();
    await render();
    await selectAll(first);
    await drag(first);
    await press(first, "pointerdown");
    await press(first, "pointercancel");
    expect(shown()).toBeNull();
  });

  it("does not redraw the thread while the selection is still moving", async () => {
    let paints = 0;
    function Host({ composerRef }: { composerRef: { current: ComposerHandle | null } }) {
      paints += 1;
      return <SelectToolbar composerRef={composerRef} />;
    }
    const { first } = chat();
    const host = document.createElement("div");
    document.body.appendChild(host);
    const local = createRoot(host);
    const ref = { current: composer() };
    await act(async () => {
      local.render(<Host composerRef={ref} />);
    });
    await selectAll(first);
    const before = paints;
    await act(async () => {
      first.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, pointerType: "mouse" }));
      document.dispatchEvent(new Event("selectionchange"));
      document.dispatchEvent(new Event("selectionchange"));
    });
    expect(document.querySelector(".select-toolbar:not([hidden])")).toBeNull();
    expect(paints).toBe(before);
    await act(async () => local.unmount());
  });
});

const callsOpt: { focus?: boolean } = {};

function press(key: string, init: KeyboardEventInit = {}, keyCode?: number) {
  const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init });
  if (keyCode != null) Object.defineProperty(event, "keyCode", { value: keyCode });
  return event;
}

async function typeOver(target: EventTarget, event: KeyboardEvent) {
  await act(async () => {
    target.dispatchEvent(event);
  });
  return event;
}

describe("type to quote", () => {
  const quote = { id: "m1", from: "bot", partial: true, text: "첫 문장입니다" };

  async function armed() {
    const { first } = chat();
    const field = document.createElement("div");
    field.className = "composer-input";
    field.contentEditable = "true";
    field.textContent = "쓰던 글";
    document.querySelector(".composer-box")!.append(field);
    const ref = await render(false, true);
    const order: string[] = [];
    ref.current = {
      ...ref.current!,
      focus() {
        order.push("focus");
        field.focus();
        const sel = document.getSelection();
        const range = document.createRange();
        range.selectNodeContents(field);
        range.collapse(false);
        sel?.removeAllRanges();
        sel?.addRange(range);
      },
      replyTo(target, opts) {
        order.push("reply");
        calls.reply = target;
        callsOpt.focus = opts?.focus;
      },
      appendText(extra) {
        calls.extra = extra;
      },
    };
    await selectAll(first);
    await drag(first);
    return { field, order, first };
  }

  beforeEach(() => {
    callsOpt.focus = undefined;
  });

  afterEach(() => {
    delete window.__CREW_WEB__;
  });

  it("does nothing while the setting is off", async () => {
    const { first } = chat();
    await render();
    await selectAll(first);
    await drag(first);
    const event = await typeOver(window, press("a"));
    expect(calls.reply).toBeUndefined();
    expect(event.defaultPrevented).toBe(false);
    expect(document.querySelector(".select-toolbar")).not.toBeNull();
  });

  it("quotes once, keeps the draft, and leaves the letter for the field", async () => {
    const { field, order } = await armed();
    const event = await typeOver(window, press("a"));
    expect(order).toEqual(["focus", "reply"]);
    expect(callsOpt.focus).toBe(false);
    expect(calls.reply).toMatchObject(quote);
    expect(calls.extra).toBeUndefined();
    expect(field.textContent).toBe("쓰던 글");
    expect(event.defaultPrevented).toBe(false);
    const sel = document.getSelection();
    expect(sel?.isCollapsed).toBe(true);
    expect(field.contains(sel?.anchorNode ?? null)).toBe(true);
  });

  it("quotes a shifted letter and the first jamo, then ignores keys already in the field", async () => {
    const { field, order } = await armed();
    await typeOver(window, press("A", { shiftKey: true }));
    expect(calls.reply).toMatchObject(quote);
    expect(order).toEqual(["focus", "reply"]);
    calls.reply = undefined;
    await typeOver(field, press("ㄴ", { isComposing: true }));
    expect(calls.reply).toBeUndefined();
    expect(field.textContent).toBe("쓰던 글");
  });

  it("moves focus for a composition key without inserting it", async () => {
    const { field, order } = await armed();
    const event = await typeOver(window, press("Process", { isComposing: true }, 229));
    expect(order).toEqual(["focus", "reply"]);
    expect(calls.reply).toMatchObject(quote);
    expect(calls.extra).toBeUndefined();
    expect(field.textContent).toBe("쓰던 글");
    expect(event.defaultPrevented).toBe(false);
    calls.reply = undefined;
    await typeOver(field, press("ㄴ", { isComposing: true }, 229));
    expect(calls.reply).toBeUndefined();
    expect(order).toEqual(["focus", "reply"]);
  });

  it("leaves shortcuts and editing keys alone", async () => {
    const { first } = chat();
    await render(false, true);
    await selectAll(first);
    await drag(first);
    const skipped = [
      press("c", { metaKey: true }),
      press("c", { ctrlKey: true }),
      press("a", { altKey: true }),
      press("ArrowLeft"),
      press("Tab"),
      press("Enter"),
      press(" "),
      press("Backspace"),
      press("F5"),
      press("?", { shiftKey: true }),
      press("a", { repeat: true }),
    ];
    for (const event of skipped) {
      await typeOver(window, event);
      expect(calls.reply).toBeUndefined();
      expect(event.defaultPrevented).toBe(false);
    }
    expect(document.querySelector(".select-toolbar")).not.toBeNull();
  });

  it("does nothing for a selection that cannot be replied to", async () => {
    const { first, second } = chat();
    await render(false, true);
    first.classList.add("streaming");
    await selectAll(first);
    await drag(first);
    await typeOver(window, press("a"));
    expect(calls.reply).toBeUndefined();
    const start = first.firstChild as Text;
    const end = second.firstChild as Text;
    const range = document.createRange();
    range.setStart(start, 0);
    range.setEnd(end, end.data.length);
    await act(async () => {
      document.getSelection()?.removeAllRanges();
      document.getSelection()?.addRange(range);
    });
    await drag(second);
    await typeOver(window, press("b"));
    expect(calls.reply).toBeUndefined();
  });

  it("quotes the open half and skips the other half of a split", async () => {
    document.body.innerHTML = "";
    const split = document.createElement("div");
    split.className = "chat-split";
    split.dataset.open = "0";
    function pane(slot: string, text: string) {
      const section = document.createElement("section");
      section.dataset.slot = slot;
      const thread = document.createElement("div");
      thread.className = "thread";
      const row = bubble(text, { id: "m" + slot });
      thread.append(row);
      section.append(thread);
      return { section, el: row.querySelector(".bubble") as HTMLElement };
    }
    const open = pane("0", "열린 칸");
    const shut = pane("1", "다른 칸");
    split.append(open.section, shut.section);
    document.body.append(split);
    const ref = await render(false, true);
    await selectAll(shut.el);
    await drag(shut.el);
    await typeOver(window, press("a"));
    expect(calls.reply).toBeUndefined();
    await selectAll(open.el);
    await drag(open.el);
    await typeOver(window, press("a"));
    expect(calls.reply).toMatchObject({ id: "m0", partial: true, text: "열린 칸" });
    expect(ref.current).toBeTruthy();
  });

  it("does nothing in a field, on a question card, or under a dialog, menu, or preview", async () => {
    const { first } = chat();
    await render(false, true);
    await selectAll(first);
    await drag(first);
    const input = document.createElement("input");
    document.body.append(input);
    await typeOver(input, press("a"));
    const card = document.createElement("div");
    card.className = "choice-card";
    const button = document.createElement("button");
    card.append(button);
    document.body.append(card);
    await typeOver(button, press("A"));
    expect(calls.reply).toBeUndefined();
    for (const html of [
      '<div class="modal open"></div>',
      '<div class="overlay open"></div>',
      '<div role="dialog"></div>',
      '<div class="ctx open"></div>',
      '<div role="menu"></div>',
      '<div class="img-preview"></div>',
    ]) {
      const held = document.createElement("div");
      held.innerHTML = html;
      document.body.append(held);
      await typeOver(window, press("a"));
      expect(calls.reply).toBeUndefined();
      held.remove();
    }
  });

  it("quotes while a file pane is open, and skips a key that lands inside it", async () => {
    const { field } = await armed();
    const view = document.createElement("div");
    view.className = "file-view";
    const inside = document.createElement("div");
    inside.tabIndex = 0;
    view.append(inside);
    document.body.append(view);
    inside.focus();
    const stayed = await typeOver(inside, press("f"));
    expect(document.activeElement).toBe(inside);
    expect(calls.reply).toBeUndefined();
    expect(stayed.defaultPrevented).toBe(false);
    expect(document.querySelector(".select-toolbar")).not.toBeNull();
    const event = await typeOver(document.body, press("a"));
    expect(calls.reply).toMatchObject(quote);
    expect(event.defaultPrevented).toBe(false);
    expect(field.textContent).toBe("쓰던 글");
  });

  it("does nothing on the phone site even when the setting is on", async () => {
    window.__CREW_WEB__ = true;
    const { first } = chat();
    await render(false, true);
    await selectAll(first);
    await drag(first);
    await typeOver(window, press("a"));
    expect(calls.reply).toBeUndefined();
  });
});
