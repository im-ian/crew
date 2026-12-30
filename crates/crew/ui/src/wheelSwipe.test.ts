// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installSwipeReply } from "./mobile";
import { REPLY_PX, SWIPE_MAX, swipeOffset } from "./swipeReply";
import { installWheelSwipe, swipeThread, SCROLL_PHASE_EVENT, STUCK_MS, IDLE_MS, type ScrollNotice } from "./wheelSwipe";

/** A push of two fingers: [deltaX, deltaY] per wheel, as a trackpad sends them. Negative x: fingers moving right. */
type Steps = [number, number][];
const RIGHT: Steps = [[-2, 0], [-6, 0], [-12, -1], [-18, -1], [-22, -1], [-20, 0], [-14, 0], [-8, 0]];
const LEFT: Steps = RIGHT.map(([x, y]) => [-x, y]);
const SHORT: Steps = [[-2, 0], [-5, 0], [-9, 0], [-8, 0], [-6, 0], [-4, 0]];
const BACK: Steps = [[2, 0], [8, 0], [14, 0], [18, 0], [16, 0], [10, 0], [6, 0]];
const UP: Steps = [[0, 4], [-1, 12], [-2, 30], [-6, 48], [-9, 52], [-22, 30]];
const SLANT: Steps = [[-6, 5], [-9, 8], [-14, 12], [-18, 14], [-18, 15]];
/** What a flick leaves coasting: smaller every time. */
const COAST: Steps = [-18, -16, -14, -12, -10, -9, -8, -7, -6, -5, -4, -3, -2, -2, -1, -1].map((x) => [x, 0]);

let replies: string[];
/** Rows whose bookmark button was pressed. */
let marks: string[];
let off: (() => void) | undefined;

function row(id: string, inner = "words") {
  return `<div class="bubble-row has-actions" id="${id}"><div class="bubble">${inner}</div><div class="msg-actions"><button class="reply-btn"></button><button class="bookmark-btn"></button></div></div>`;
}

const $ = (selector: string) => document.querySelector<HTMLElement>(selector)!;
const bubble = (id = "a") => $(`#${id} > .bubble`);
const arrow = (id = "a") => document.querySelector<HTMLElement>(`#${id} > .swipe-reply`);
const pulled = (id = "a") => Number(/translateX\((-?[\d.]+)px\)/.exec(bubble(id).style.transform)?.[1] ?? 0);
const later = (ms: number) => vi.advanceTimersByTime(ms);
const say = (notice: ScrollNotice) => window.dispatchEvent(new CustomEvent(SCROLL_PHASE_EVENT, { detail: notice }));

/** A wheel as a browser makes it; this DOM drops the held keys and buttons, so they are set here. */
function wheel(init: WheelEventInit) {
  const e = new WheelEvent("wheel", { bubbles: true, cancelable: true, ...init });
  const held = { shiftKey: false, ctrlKey: false, metaKey: false, altKey: false, buttons: 0 };
  for (const [key, value] of Object.entries(held)) {
    Object.defineProperty(e, key, { value: init[key as keyof typeof held] ?? value });
  }
  Object.defineProperty(e, "timeStamp", { value: Date.now() });
  return e;
}

/** Send wheels 8ms apart; answers whether each was kept from scrolling. */
function push(steps: Steps, on: Element = bubble(), extra: WheelEventInit = {}) {
  return steps.map(([deltaX, deltaY]) => {
    later(8);
    const e = wheel({ deltaX, deltaY, ...extra });
    on.dispatchEvent(e);
    return e.defaultPrevented;
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  document.body.innerHTML = `<div class="thread">${row("a")}${row("b")}<div class="bubble-row" id="plain"><div class="bubble">no reply</div></div></div>`;
  swipeThread($(".thread"));
  replies = [];
  marks = [];
  document.addEventListener("click", note);
});
afterEach(() => {
  off?.();
  off = undefined;
  document.removeEventListener("click", note);
  document.getSelection()?.removeAllRanges();
  vi.useRealTimers();
});
function note(e: Event) {
  const hit = (e.target as Element).closest(".reply-btn, .bookmark-btn");
  if (hit) (hit.matches(".reply-btn") ? replies : marks).push(hit.closest(".bubble-row")!.id);
}

describe("with the app's word on the fingers (macOS)", () => {
  beforeEach(() => {
    off = installWheelSwipe({ phases: true });
  });
  const swipe = (steps: Steps, on?: Element) => {
    say("begin");
    push(steps, on);
    say("end");
    later(60);
  };

  it("replies to a push right and bookmarks one left, once, when the fingers lift", () => {
    say("begin");
    push(RIGHT);
    expect(pulled()).toBeGreaterThan(REPLY_PX);
    expect(arrow()!.classList.contains("is-armed")).toBe(true);
    expect($("#a").classList.contains("is-swiping")).toBe(true);
    later(3000);
    // Fingers resting on the pad send nothing, and nothing starts.
    expect(replies).toEqual([]);
    say("end");
    later(60);
    expect(replies).toEqual(["a"]);
    expect(pulled()).toBe(0);
    later(400);
    expect(arrow()).toBeNull();
    expect($("#a").classList.contains("is-swiping")).toBe(false);

    swipe(LEFT, bubble("b"));
    expect(replies).toEqual(["a"]);
    expect(marks).toEqual(["b"]);
  });

  it("shows what the side does, and takes a bookmark off one that has it", () => {
    say("begin");
    push(RIGHT);
    expect(arrow()!.dataset.act).toBe("reply");
    say("cancel");
    later(400);
    say("begin");
    push(LEFT);
    expect(arrow()!.dataset.act).toBe("add");
    say("cancel");
    later(400);
    $("#a .bookmark-btn").dataset.on = "true";
    say("begin");
    push(LEFT);
    expect(arrow()!.dataset.act).toBe("remove");
    say("end");
    later(60);
    expect(marks).toEqual(["a"]);
  });

  it("lets the circle show a save, and only a save", () => {
    swipe(LEFT);
    expect(arrow()!.classList.contains("is-saved")).toBe(true);
    expect($("#a .bookmark-btn").dataset.swiped).toBe("");
    later(400);
    $("#b .bookmark-btn").dataset.on = "true";
    swipe(LEFT, bubble("b"));
    expect(arrow("b")!.classList.contains("is-saved")).toBe(false);
    expect($("#b .bookmark-btn").dataset.swiped).toBeUndefined();
    later(400);
    swipe(RIGHT);
    expect(arrow()!.classList.contains("is-saved")).toBe(false);
  });

  it("shows a save the same way on a picture group", () => {
    bubble().className = "msg-media";
    swipe(LEFT, $("#a .msg-media"));
    expect(marks).toEqual(["a"]);
    expect(arrow()!.classList.contains("is-saved")).toBe(true);
    expect($("#a .bookmark-btn").dataset.swiped).toBe("");
  });

  it("does only what the side it was let go on does", () => {
    say("begin");
    push(RIGHT);
    push([...LEFT, ...LEFT]);
    say("end");
    later(60);
    expect(marks).toEqual(["a"]);
    expect(replies).toEqual([]);
  });

  it("does not go left where there is no bookmark", () => {
    $("#a .bookmark-btn").remove();
    say("begin");
    push(LEFT);
    expect(pulled()).toBe(0);
    say("end");
    later(60);
    expect(replies).toEqual([]);
  });

  it("puts the arrow on the side the balloon left", () => {
    say("begin");
    push(RIGHT);
    expect(parseFloat(arrow()!.style.left)).toBeLessThan(pulled());
    say("cancel");
    later(400);
    say("begin");
    push(LEFT);
    expect(pulled()).toBeLessThan(-REPLY_PX);
    expect(parseFloat(arrow()!.style.left)).toBeGreaterThan(pulled());
    say("cancel");
  });

  it("goes back for a short push, and for one taken back", () => {
    swipe(SHORT);
    expect(replies).toEqual([]);
    expect(pulled()).toBe(0);
    say("begin");
    push(RIGHT);
    push(BACK);
    expect(pulled()).toBeLessThan(REPLY_PX);
    say("end");
    later(60);
    expect(replies).toEqual([]);
  });

  it("leaves a scroll alone to its end, coasting and all", () => {
    for (const steps of [UP, SLANT]) {
      say("begin");
      expect(push(steps)).not.toContain(true);
      // The same fingers then going sideways stays a scroll.
      expect(push(RIGHT)).not.toContain(true);
      say("end");
      say("momentum-begin");
      push(COAST);
      say("momentum-end");
      later(500);
    }
    expect(replies).toEqual([]);
    expect(arrow()).toBeNull();
  });

  it("holds the chat still while swiping and while that swipe coasts", () => {
    say("begin");
    const kept = push([...RIGHT, [-3, 6], [-2, 9]]);
    expect(kept).not.toContain(false);
    say("end");
    later(60);
    say("momentum-begin");
    expect(push([[-4, 8], [-3, 6]])).toEqual([true, true]);
  });

  it("adds nothing that coasts to a push let go short", () => {
    say("begin");
    push(SHORT);
    const at = pulled();
    say("end");
    say("momentum-begin");
    push(COAST);
    later(500);
    expect(replies).toEqual([]);
    expect(at).toBeLessThan(REPLY_PX);
    expect(pulled()).toBe(0);
    say("momentum-end");
    expect(replies).toEqual([]);
  });

  it("decides where the fingers were when coasting starts, without waiting", () => {
    say("begin");
    push(RIGHT);
    say("end");
    say("momentum-begin");
    expect(replies).toEqual(["a"]);
    push(COAST);
    later(500);
    say("momentum-end");
    expect(replies).toEqual(["a"]);
  });

  it("counts wheels that come in after the lift is told", () => {
    say("begin");
    push(RIGHT.slice(0, 3));
    say("end");
    push(RIGHT.slice(3));
    expect(replies).toEqual([]);
    later(60);
    expect(replies).toEqual(["a"]);
  });

  it("keeps the first move when wheels come before the begin", () => {
    push(RIGHT.slice(0, 4));
    // Not shown until the app says these are fingers.
    expect(arrow()).toBeNull();
    say("begin");
    push(RIGHT.slice(4, 5));
    expect(pulled()).toBeGreaterThan(REPLY_PX - 5);
    say("end");
    later(60);
    expect(replies).toEqual(["a"]);
  });

  it("does nothing for a mouse wheel, which has no begin", () => {
    for (let i = 0; i < 6; i++) {
      push([[-100, 0]]);
      later(200);
    }
    expect(arrow()).toBeNull();
    expect(pulled()).toBe(0);
    expect(replies).toEqual([]);
  });

  it("starts one reply for each of two pushes in a row, on their own balloons", () => {
    say("begin");
    push(RIGHT);
    say("end");
    // The next one lands before the settle.
    say("begin");
    expect(replies).toEqual(["a"]);
    push(RIGHT, bubble("b"));
    say("end");
    later(60);
    expect(replies).toEqual(["a", "b"]);
  });

  it("stays with the balloon it started on when the pointer slides to the next", () => {
    say("begin");
    push(RIGHT.slice(0, 4));
    push(RIGHT.slice(4), bubble("b"));
    say("end");
    later(60);
    expect(replies).toEqual(["a"]);
  });

  it("goes back without a reply when cancelled, on blur, or when the lift never comes", () => {
    for (const stop of [() => say("cancel"), () => window.dispatchEvent(new Event("blur")), () => later(STUCK_MS + 1)]) {
      say("begin");
      push(RIGHT);
      stop();
      expect(pulled()).toBe(0);
      later(400);
      expect(arrow()).toBeNull();
      say("end");
      later(60);
      expect(replies).toEqual([]);
    }
  });

  it("goes back when the balloon under the fingers is swapped or removed", async () => {
    say("begin");
    push(RIGHT.slice(0, 5));
    const old = bubble();
    old.replaceWith(Object.assign(document.createElement("div"), { className: "bubble", textContent: "more words" }));
    await Promise.resolve();
    expect($("#a").classList.contains("is-swiping")).toBe(false);
    later(400);
    expect(arrow()).toBeNull();
    expect(old.style.transform).toBe("");
    push(RIGHT.slice(5));
    say("end");
    later(60);
    expect(pulled()).toBe(0);
    expect(replies).toEqual([]);

    say("begin");
    push(RIGHT, bubble("b"));
    $("#b").remove();
    say("end");
    later(60);
    expect(replies).toEqual([]);
  });

  it("goes on while the reply under it is still being written", () => {
    say("begin");
    push(RIGHT.slice(0, 4));
    bubble().append(" and more");
    push(RIGHT.slice(4));
    say("end");
    later(60);
    expect(replies).toEqual(["a"]);
  });

  const quiet = () => {
    swipe(RIGHT);
    expect(replies).toEqual([]);
    expect(arrow()).toBeNull();
  };

  it("leaves a box that scrolls sideways its whole gesture, at its end too", () => {
    bubble().innerHTML = `<div class="md-table" style="overflow-x: auto"><table><tbody><tr><td id="cell">1</td></tr></tbody></table></div><pre style="overflow-x: auto"><code id="code">x</code></pre>`;
    for (const [box, cell] of [[$(".md-table"), $("#cell")], [$("pre"), $("#code")]]) {
      Object.defineProperty(box, "scrollWidth", { value: 600 });
      Object.defineProperty(box, "clientWidth", { value: 300 });
      box.scrollLeft = 300;
      say("begin");
      expect(push(RIGHT, cell)).not.toContain(true);
      say("end");
      later(60);
    }
    expect(replies).toEqual([]);
  });

  it("leaves a picture grid and a card stack alone", () => {
    for (const kind of ["md-gallery", "choice-stack"]) {
      bubble().innerHTML = `<div class="${kind}"><span id="in">x</span></div>`;
      swipe(RIGHT, $("#in"));
    }
    expect(replies).toEqual([]);
  });

  it("does nothing on a line with no reply button", () => {
    swipe(RIGHT, $("#plain > .bubble"));
    expect(replies).toEqual([]);
    expect(document.querySelector(".swipe-reply")).toBeNull();
  });

  it("does nothing while text is selected", () => {
    document.getSelection()!.selectAllChildren(bubble("b"));
    quiet();
  });

  it.each([
    '<div class="modal open"></div>',
    '<div role="menu"></div>',
    '<div class="img-preview"></div>',
    '<div class="reply-bar is-editing"></div>',
  ])("does nothing while %s is up", (layer) => {
    document.body.insertAdjacentHTML("beforeend", layer);
    quiet();
  });

  it("does not reply when a dialog comes up during the push", () => {
    say("begin");
    push(RIGHT);
    document.body.insertAdjacentHTML("beforeend", '<div class="modal open"></div>');
    say("end");
    later(60);
    expect(replies).toEqual([]);
  });

  it.each([{ shiftKey: true }, { ctrlKey: true }, { metaKey: true }, { altKey: true }, { buttons: 1 }, { deltaMode: 1 }])(
    "does not start with %o",
    (extra) => {
      say("begin");
      expect(push(RIGHT, bubble(), extra)).not.toContain(true);
      say("end");
      later(60);
      expect(replies).toEqual([]);
      expect(arrow()).toBeNull();
    },
  );

  it("does not start with a mouse button held, and stops when one goes down", () => {
    bubble().dispatchEvent(new Event("pointerdown", { bubbles: true }));
    quiet();
    bubble().dispatchEvent(new Event("pointerup", { bubbles: true }));
    say("begin");
    push(RIGHT);
    bubble().dispatchEvent(new Event("pointerdown", { bubbles: true }));
    say("end");
    later(60);
    expect(replies).toEqual([]);
    expect(pulled()).toBe(0);
  });

  it("stops at the chat's edge, still arming by how far the fingers went", () => {
    const at = (left: number, right: number) => () => ({ left, right, width: right - left }) as DOMRect;
    $(".thread").getBoundingClientRect = at(0, 400);
    bubble().getBoundingClientRect = at(60, 380);
    say("begin");
    push(RIGHT);
    expect(pulled()).toBe(19);
    expect(arrow()!.classList.contains("is-armed")).toBe(true);
    say("cancel");
    say("begin");
    push([...LEFT, ...LEFT, ...LEFT]);
    expect(pulled()).toBe(-59);
    say("end");
    later(60);
    expect(marks).toEqual(["a"]);
    expect(replies).toEqual([]);
    expect(SWIPE_MAX).toBeGreaterThan(59);
  });
});

describe("guessing from the wheel alone (Windows, a browser)", () => {
  beforeEach(() => {
    off = installWheelSwipe({ phases: false });
  });

  it("replies to a push right and bookmarks one left once the wheels stop", () => {
    push(RIGHT);
    expect(arrow()!.classList.contains("is-armed")).toBe(true);
    expect(replies).toEqual([]);
    later(IDLE_MS + 10);
    expect(replies).toEqual(["a"]);
    expect(pulled()).toBe(0);
    push(LEFT, bubble("b"));
    later(IDLE_MS + 10);
    expect(replies).toEqual(["a"]);
    expect(marks).toEqual(["b"]);
  });

  it("goes back for a short push, and for one taken back", () => {
    push(SHORT);
    later(IDLE_MS + 10);
    push(RIGHT);
    push(BACK);
    later(IDLE_MS + 10);
    expect(replies).toEqual([]);
    expect(pulled()).toBe(0);
  });

  it("decides where the fingers left it when the wheels start to coast", () => {
    push(RIGHT.slice(0, 5));
    push(COAST);
    expect(replies).toEqual(["a"]);
    later(IDLE_MS + 10);
    expect(replies).toEqual(["a"]);
  });

  it("starts nothing from coasting that would have carried a short push over", () => {
    push([[-2, 0], [-6, 0], [-12, 0], [-18, 0]]);
    expect(pulled()).toBeLessThan(REPLY_PX);
    push(COAST);
    later(IDLE_MS + 10);
    expect(replies).toEqual([]);
  });

  it("does not take a slow pull back for coasting", () => {
    push(RIGHT);
    push([[9, 0], [8, 0], [7, 0], [6, 0], [5, 0], [4, 0], [3, 0], [2, 0]]);
    expect(replies).toEqual([]);
  });

  it("drops a swipe that turns up or down", () => {
    push(RIGHT);
    push([[-2, 30], [-1, 40], [0, 40]]);
    later(IDLE_MS + 10);
    expect(replies).toEqual([]);
    expect(pulled()).toBe(0);
  });

  it("leaves a scroll and its coasting alone", () => {
    for (const steps of [UP, SLANT]) {
      expect(push(steps)).not.toContain(true);
      expect(push([...RIGHT, ...COAST])).not.toContain(true);
      later(IDLE_MS + 10);
    }
    expect(replies).toEqual([]);
  });

  it("does not start for a tilt or notched wheel, or a single jolt", () => {
    push([[-100, 0], [-100, 0], [-100, 0], [-100, 0]]);
    later(IDLE_MS + 10);
    const e = wheel({ deltaX: -33 });
    Object.defineProperty(e, "wheelDeltaX", { value: 120 });
    bubble().dispatchEvent(e);
    push([[-33, 0], [-33, 0], [-33, 0]]);
    later(IDLE_MS + 10);
    push([[-30, 0], [-40, 0]]);
    later(IDLE_MS + 10);
    expect(replies).toEqual([]);
  });

  it("does not start with Shift held or a pinch", () => {
    for (const extra of [{ shiftKey: true }, { ctrlKey: true }]) {
      push(RIGHT, bubble(), extra);
      later(IDLE_MS + 10);
    }
    expect(replies).toEqual([]);
  });
});

describe("where the balloon stops", () => {
  const box = (el: Element, left: number, right: number, top = 0, bottom = 40) => {
    el.getBoundingClientRect = () => ({ left, right, top, bottom, width: right - left, height: bottom - top }) as DOMRect;
  };

  // A bot's row: its face, then its words ten pixels on.
  const beside = (faceTop: number) => {
    document.body.innerHTML = `<div class="thread"><div class="row them"><div class="avatar msg-avatar"></div><div class="channel-msg">${row("a")}</div></div></div>`;
    swipeThread($(".thread"));
    box($(".thread"), 0, 500);
    box($(".avatar"), 20, 52, faceTop, faceTop + 32);
    box(bubble(), 62, 400);
    off = installWheelSwipe({ phases: true });
    say("begin");
    push(LEFT);
  };

  it("short of the bot's face beside it, the arrow still out", () => {
    beside(0);
    expect(pulled()).toBe(-9);
    expect(arrow()).not.toBeNull();
    say("end");
    later(60);
    expect(marks).toEqual(["a"]);
  });

  it("at the chat's edge when the face is above or below it", () => {
    beside(200);
    expect(pulled()).toBe(-61);
    say("cancel");
  });

  // A wide bot's balloon on a 390px phone, 14px in from the left.
  it("not at the edge under a finger, the arrow kept on screen", () => {
    document.body.innerHTML = `<div class="thread">${row("a")}</div>`;
    box($(".thread"), 0, 390);
    box($("#a"), 14, 376);
    box(bubble(), 14, 356);
    Object.defineProperty(bubble(), "offsetWidth", { value: 342 });
    const stop = installSwipeReply();
    const touch = (type: string, x: number) => {
      const e = new Event(type, { bubbles: true, cancelable: true });
      Object.defineProperty(e, "touches", { value: [{ clientX: x, clientY: 20 }] });
      bubble().dispatchEvent(e);
    };
    for (const dx of [80, -80]) {
      touch("touchstart", 100);
      touch("touchmove", 100 + Math.sign(dx) * 12);
      // Unclamped, the arrow would start off the screen on the way right.
      if (dx > 0) expect(arrow()!.style.left).toBe("-12px");
      touch("touchmove", 100 + dx);
      expect(pulled()).toBe(swipeOffset(dx));
      expect(Number.parseFloat(arrow()!.style.left)).toBeGreaterThanOrEqual(-12);
      expect(Number.parseFloat(arrow()!.style.left)).toBeLessThanOrEqual(344);
      touch("touchend", 100 + dx);
      later(400);
    }
    expect(replies).toEqual(["a"]);
    expect(marks).toEqual(["a"]);
    stop();
  });
});

describe("who may stop a wheel", () => {
  it("is a chat column, and nothing on the document", () => {
    const added = vi.spyOn(document, "addEventListener");
    off = installWheelSwipe({ phases: true });
    const wheels = added.mock.calls.filter(([type]) => type === "wheel");
    expect(wheels.map(([, , options]) => options)).toEqual([{ capture: true, passive: true }]);
    added.mockRestore();
  });

  it("is every chat column there is, one made later too", () => {
    off = installWheelSwipe({ phases: true });
    document.body.insertAdjacentHTML("beforeend", `<div class="thread peek-thread" id="side">${row("c")}</div>`);
    const stop = swipeThread($("#side"));
    say("begin");
    expect(push(RIGHT, bubble("c"))).toContain(true);
    say("end");
    later(60);
    expect(replies).toEqual(["c"]);
    stop();
    say("begin");
    expect(push(RIGHT, bubble("c"))).not.toContain(true);
    say("cancel");
  });

  // A column that forgot would scroll up and down under its own swipe.
  it("is taken by every component that draws one", () => {
    const sources = import.meta.glob<string>("./components/*.tsx", { query: "?raw", import: "default", eager: true });
    const drawing = Object.entries(sources).filter(([path, text]) => !path.includes(".test.") && /className="thread[ "]/.test(text));
    expect(drawing.map(([path]) => path).sort()).toEqual(["./components/ChatThread.tsx", "./components/PeekRoom.tsx"]);
    for (const [, text] of drawing) expect(text).toContain("useSwipeThread(");
  });
});
