/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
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

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
});

const shots: Shot[] = [
  { src: "https://example.com/a.png", alt: "하나", kind: "image" },
  { src: "https://example.com/b.png", alt: "둘", kind: "image" },
];

function stage(): HTMLElement {
  const el = document.querySelector<HTMLElement>(".img-preview");
  if (!el) throw new Error("no preview");
  return el;
}

/** The frame's transform as numbers: translate x, y and scale. */
function view(): { x: number; y: number; scale: number } {
  const t = document.querySelector<HTMLElement>(".img-preview-frame")?.style.transform ?? "";
  const m = /translate\((-?[\d.e+-]+)px, (-?[\d.e+-]+)px\) scale\(([\d.e+-]+)\)/.exec(t);
  if (!m) throw new Error(`unreadable transform: ${t}`);
  return { x: Number(m[1]), y: Number(m[2]), scale: Number(m[3]) };
}

function fingers(...spots: [number, number][]): Touch[] {
  return spots.map(([x, y], i) => ({ identifier: i, clientX: x, clientY: y }) as Touch);
}

function touch(type: string, on: [number, number][], target: EventTarget = stage()) {
  const e = new TouchEvent(type, { touches: fingers(...on), bubbles: true, cancelable: true });
  act(() => target.dispatchEvent(e));
  return e;
}

describe("a pinch in the picture preview", () => {
  it("grows the picture under two fingers and keeps the page from zooming", () => {
    mount(<MediaPreview shots={shots} start={0} onClose={() => {}} />);
    expect(touch("touchstart", [[100, 100]]).defaultPrevented).toBe(false);
    expect(touch("touchstart", [[100, 100], [200, 100]]).defaultPrevented).toBe(true);
    expect(touch("touchmove", [[50, 100], [250, 100]]).defaultPrevented).toBe(true);
    expect(view().scale).toBeCloseTo(2);
    expect(stage().classList.contains("is-zoomed")).toBe(true);
    // Pinching back in past the fit returns to it.
    touch("touchmove", [[140, 100], [160, 100]]);
    expect(view()).toEqual({ x: 0, y: 0, scale: 1 });
    touch("touchend", []);
    expect(stage().classList.contains("is-zoomed")).toBe(false);
  });

  it("lets the touches zoom, not the phone's gesture events that come with them", () => {
    mount(<MediaPreview shots={shots} start={0} onClose={() => {}} />);
    touch("touchstart", [[100, 100], [200, 100]]);
    const g = Object.assign(new Event("gesturechange", { bubbles: true, cancelable: true }), { scale: 5 });
    act(() => stage().dispatchEvent(g));
    expect(g.defaultPrevented).toBe(true);
    expect(view().scale).toBe(1);
    touch("touchmove", [[75, 100], [225, 100]]);
    expect(view().scale).toBeCloseTo(1.5);
  });

  it("zooms on a trackpad gesture that has no point, instead of losing the picture", () => {
    mount(<MediaPreview shots={shots} start={0} onClose={() => {}} />);
    const start = new Event("gesturestart", { bubbles: true, cancelable: true });
    const change = Object.assign(new Event("gesturechange", { bubbles: true, cancelable: true }), { scale: 2 });
    act(() => {
      stage().dispatchEvent(start);
      stage().dispatchEvent(change);
    });
    expect(start.defaultPrevented).toBe(true);
    const v = view();
    expect(v.scale).toBeCloseTo(2);
    expect(Number.isFinite(v.x) && Number.isFinite(v.y)).toBe(true);
  });

  it("does not turn the page or close when the pinch's last finger slides off", async () => {
    const onClose = vi.fn();
    mount(<MediaPreview shots={shots} start={0} onClose={onClose} />);
    const s = stage();
    await act(async () => {
      s.dispatchEvent(new PointerEvent("pointerdown", { pointerId: 1, clientX: 300, clientY: 100, button: 0, bubbles: true, pointerType: "touch" }));
    });
    touch("touchstart", [[300, 100]]);
    touch("touchstart", [[300, 100], [400, 100]]);
    touch("touchmove", [[300, 100], [420, 100]]);
    touch("touchend", [[300, 100]]);
    touch("touchmove", [[100, 100]]);
    await act(async () => {
      s.dispatchEvent(new PointerEvent("pointerup", { pointerId: 1, clientX: 100, clientY: 100, button: 0, bubbles: true, pointerType: "touch" }));
      s.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    });
    expect(document.querySelector(".img-preview img")?.getAttribute("src")).toBe(shots[0].src);
    expect(onClose).not.toHaveBeenCalled();
  });

  it("leaves a pinch outside the preview to the page", () => {
    mount(<MediaPreview shots={shots} start={0} onClose={() => {}} />);
    const outside = document.createElement("div");
    document.body.appendChild(outside);
    expect(touch("touchstart", [[10, 10], [60, 10]], outside).defaultPrevented).toBe(false);
    expect(view().scale).toBe(1);
  });
});

describe("a double tap in the picture preview", () => {
  const tap = (spot: [number, number], at: number) => {
    const img = document.querySelector<HTMLElement>(".img-preview-frame img")!;
    const f = fingers(spot);
    act(() => {
      img.dispatchEvent(new TouchEvent("touchstart", { touches: f, bubbles: true, cancelable: true }));
    });
    const end = new TouchEvent("touchend", { touches: [], changedTouches: f, bubbles: true, cancelable: true });
    vi.spyOn(end, "timeStamp", "get").mockReturnValue(at);
    act(() => img.dispatchEvent(end));
    return end;
  };

  it("zooms in on the second tap, and back out on the next two, with no dblclick after it", () => {
    mount(<MediaPreview shots={shots} start={0} onClose={() => {}} />);
    expect(tap([100, 100], 1000).defaultPrevented).toBe(false);
    expect(view().scale).toBe(1);
    expect(tap([102, 101], 1200).defaultPrevented).toBe(true);
    expect(view().scale).toBeGreaterThan(1);
    tap([100, 100], 3000);
    tap([100, 100], 3150);
    expect(view().scale).toBe(1);
  });

  it("does not count two taps that are slow or far apart", () => {
    mount(<MediaPreview shots={shots} start={0} onClose={() => {}} />);
    tap([100, 100], 1000);
    tap([100, 100], 1600);
    expect(view().scale).toBe(1);
    tap([300, 300], 1700);
    expect(view().scale).toBe(1);
  });
});

