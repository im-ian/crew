/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { MediaPreview, type Shot } from "./MediaPreview";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});
vi.mock("../clipboard", () => ({
  writeClipboardImage: vi.fn(async () => {}),
  canWriteClipboardImage: () => false,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function mount(node: ReactNode) {
  host = document.createElement("div");
  host.id = "root";
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

// Layout: the picture is 300×200 in a 400×600 window, so zoomed 2× it may move 100px sideways.
beforeEach(() => {
  Object.defineProperty(HTMLElement.prototype, "offsetWidth", { configurable: true, get: () => 300 });
  Object.defineProperty(HTMLElement.prototype, "offsetHeight", { configurable: true, get: () => 200 });
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 400 });
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 600 });
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  vi.useRealTimers();
  delete (window as { __CREW_WEB__?: boolean }).__CREW_WEB__;
  delete (HTMLElement.prototype as { offsetWidth?: number }).offsetWidth;
  delete (HTMLElement.prototype as { offsetHeight?: number }).offsetHeight;
  delete (HTMLElement.prototype as { clientWidth?: number }).clientWidth;
  delete (HTMLElement.prototype as { clientHeight?: number }).clientHeight;
});

const shots: Shot[] = [{ src: "https://example.com/a.png", alt: "하나", kind: "image" }];

const stage = () => document.querySelector<HTMLElement>(".img-preview")!;
const img = () => document.querySelector<HTMLElement>(".img-preview-frame img")!;

function view(): { x: number; y: number; scale: number } {
  const t = document.querySelector<HTMLElement>(".img-preview-frame")?.style.transform ?? "";
  const m = /translate\((-?[\d.e+-]+)px, (-?[\d.e+-]+)px\) scale\(([\d.e+-]+)\)/.exec(t);
  if (!m) throw new Error(`unreadable transform: ${t}`);
  return { x: Number(m[1]), y: Number(m[2]), scale: Number(m[3]) };
}

const fingers = (...spots: [number, number][]) =>
  spots.map(([x, y], i) => ({ identifier: i, clientX: x, clientY: y }) as Touch);

function touch(type: string, on: [number, number][], opts: { changed?: [number, number][]; target?: EventTarget } = {}) {
  const e = new TouchEvent(type, {
    touches: fingers(...on),
    changedTouches: fingers(...(opts.changed ?? [])),
    bubbles: true,
    cancelable: true,
  });
  act(() => (opts.target ?? img()).dispatchEvent(e));
  return e;
}

function zoomTwice() {
  touch("touchstart", [[200, 300], [250, 300]]);
  touch("touchmove", [[175, 300], [275, 300]]);
  touch("touchend", []);
  expect(view().scale).toBeCloseTo(2);
}

describe("one finger on a zoomed picture", () => {
  it("carries it, lets it past an edge only a little, and eases it back inside on release", () => {
    mount(<MediaPreview shots={shots} start={0} onClose={() => {}} />);
    zoomTwice();
    const from = view().x;
    touch("touchstart", [[300, 300]]);
    const move = touch("touchmove", [[350, 300]]);
    expect(move.defaultPrevented).toBe(true);
    expect(view().x).toBeCloseTo(from + 50);
    // Far past the edge (100px): follows at a fraction, never the whole way.
    touch("touchmove", [[-400, 300]]);
    expect(view().x).toBeGreaterThan(from - 700);
    expect(view().x).toBeLessThan(-100);
    touch("touchend", [], { changed: [[-400, 300]] });
    expect(view().x).toBe(-100);
  });
});

describe("a fitted picture pulled down", () => {
  it("closes once pulled far enough, and springs back when it is not", () => {
    const onClose = vi.fn();
    mount(<MediaPreview shots={shots} start={0} onClose={onClose} />);
    touch("touchstart", [[200, 200]]);
    touch("touchmove", [[200, 260]]);
    expect(stage().classList.contains("is-pulling")).toBe(true);
    touch("touchend", [], { changed: [[200, 260]] });
    expect(onClose).not.toHaveBeenCalled();
    expect(stage().classList.contains("is-pulling")).toBe(false);
    touch("touchstart", [[200, 200]]);
    touch("touchmove", [[200, 400]]);
    touch("touchend", [], { changed: [[200, 400]] });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("leaves a sideways stroke to paging", () => {
    const onClose = vi.fn();
    mount(<MediaPreview shots={shots} start={0} onClose={onClose} />);
    touch("touchstart", [[200, 200]]);
    const move = touch("touchmove", [[320, 210]]);
    expect(move.defaultPrevented).toBe(false);
    touch("touchend", [], { changed: [[320, 210]] });
    expect(onClose).not.toHaveBeenCalled();
  });
});

describe("one tap on the picture", () => {
  it("hides the tools and the name, and shows them again", () => {
    vi.useFakeTimers();
    mount(<MediaPreview shots={shots} start={0} onClose={() => {}} />);
    const tap = () => {
      touch("touchstart", [[100, 100]]);
      touch("touchend", [], { changed: [[100, 100]] });
      act(() => {
        vi.advanceTimersByTime(400);
      });
    };
    tap();
    expect(stage().classList.contains("is-bare")).toBe(true);
    tap();
    expect(stage().classList.contains("is-bare")).toBe(false);
  });
});

describe("the Back button", () => {
  it("closes the picture on the phone, and gives the history entry back when closed otherwise", () => {
    (window as { __CREW_WEB__?: boolean }).__CREW_WEB__ = true;
    const onClose = vi.fn();
    mount(<MediaPreview shots={shots} start={0} onClose={onClose} />);
    expect(window.history.state?.crewBack).toBe(true);
    window.history.replaceState(null, "");
    act(() => {
      window.dispatchEvent(new PopStateEvent("popstate"));
    });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});

describe("the phone's tool bar", () => {
  it("keeps rotate and the rest behind a ⋯ button", () => {
    mount(<MediaPreview shots={shots} start={0} onClose={() => {}} />);
    expect(document.querySelector(".img-preview-more")).toBeNull();
    act(() => document.querySelector<HTMLElement>(".bar-more")!.click());
    const items = [...document.querySelectorAll(".img-preview-more [role=menuitem]")].map((b) => b.textContent);
    expect(items).toContain("왼쪽으로 돌리기");
    expect(items).toContain("오른쪽으로 돌리기");
  });
});
