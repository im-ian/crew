/**
 * @vitest-environment happy-dom
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { watchPinchOpen } from "./pinchOpen";

let off: () => void;
beforeEach(() => {
  off = watchPinchOpen(document);
});
afterEach(() => {
  off();
  document.body.innerHTML = "";
});

function touch(type: string, spots: [number, number, EventTarget][]) {
  const touches = spots.map(([x, y, target], i) => ({ identifier: i, clientX: x, clientY: y, target }) as unknown as Touch);
  const e = new TouchEvent(type, { touches, bubbles: true, cancelable: true });
  spots[0]?.[2] ? spots[0][2].dispatchEvent(e) : document.dispatchEvent(e);
  return e;
}

function card(html: string) {
  const host = document.createElement("div");
  host.innerHTML = html;
  document.body.appendChild(host);
  return host;
}

describe("two fingers on a small picture", () => {
  it("open it when they spread, and keep the page from zooming", () => {
    const host = card('<button class="choice-media"><img /></button>');
    const btn = host.querySelector<HTMLElement>("button")!;
    const img = host.querySelector("img")!;
    const click = vi.fn();
    btn.addEventListener("click", click);
    const down = touch("touchstart", [[100, 100, img], [200, 100, img]]);
    expect(down.defaultPrevented).toBe(true);
    touch("touchmove", [[95, 100, img], [205, 100, img]]);
    expect(click).not.toHaveBeenCalled();
    const move = touch("touchmove", [[60, 100, img], [240, 100, img]]);
    expect(move.defaultPrevented).toBe(true);
    expect(click).toHaveBeenCalledTimes(1);
    touch("touchmove", [[20, 100, img], [280, 100, img]]);
    expect(click).toHaveBeenCalledTimes(1);
  });

  it("do not open it when they squeeze", () => {
    const host = card('<span class="choice-thumb" role="img"><img /></span>');
    const el = host.querySelector<HTMLElement>(".choice-thumb")!;
    const img = host.querySelector("img")!;
    const click = vi.fn();
    el.addEventListener("click", click);
    touch("touchstart", [[50, 100, img], [250, 100, img]]);
    touch("touchmove", [[100, 100, img], [200, 100, img]]);
    expect(click).not.toHaveBeenCalled();
  });

  it("are left alone off a picture, on a broken one, on two different ones, and in the big view", () => {
    const host = card(
      '<p class="text">hi</p><span class="choice-thumb is-broken"></span><button class="choice-media">a</button><button class="choice-media">b</button><div class="img-preview"><img role="button" /></div>',
    );
    const [a, b] = host.querySelectorAll<HTMLElement>("button");
    expect(touch("touchstart", [[1, 1, host.querySelector(".text")!], [9, 1, host.querySelector(".text")!]]).defaultPrevented).toBe(false);
    expect(touch("touchstart", [[1, 1, host.querySelector(".is-broken")!], [9, 1, host.querySelector(".is-broken")!]]).defaultPrevented).toBe(false);
    expect(touch("touchstart", [[1, 1, a], [9, 1, b]]).defaultPrevented).toBe(false);
    const inside = host.querySelector(".img-preview img")!;
    expect(touch("touchstart", [[1, 1, inside], [9, 1, inside]]).defaultPrevented).toBe(false);
  });

  it("reach a chat picture, a quoted picture and a feedback thumbnail", () => {
    const host = card(
      '<img role="button" class="md"><button class="reply-quote is-picture"><img /></button><button class="feedback-pic-open"><img /></button>',
    );
    const md = host.querySelector<HTMLElement>("img.md")!;
    expect(touch("touchstart", [[1, 1, md], [9, 1, md]]).defaultPrevented).toBe(true);
    for (const sel of [".reply-quote img", ".feedback-pic-open img"]) {
      const img = host.querySelector(sel)!;
      expect(touch("touchstart", [[1, 1, img], [9, 1, img]]).defaultPrevented).toBe(true);
    }
  });
});
