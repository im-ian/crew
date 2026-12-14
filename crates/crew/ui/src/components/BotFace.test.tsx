/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Avatar } from "./Avatar";
import { BotFace } from "./BotFace";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

beforeEach(() => {
  vi.spyOn(window, "matchMedia").mockImplementation((query: string) => ({
    matches: false,
    media: query,
    onchange: null,
    addListener: () => {},
    removeListener: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: () => false,
  }));
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  vi.restoreAllMocks();
});

function face(): SVGSVGElement {
  const svg = host?.querySelector("svg.avatar-face");
  if (!(svg instanceof SVGSVGElement)) throw new Error("no face");
  return svg;
}

function pointAt(svg: SVGSVGElement) {
  act(() => {
    svg.dispatchEvent(
      new PointerEvent("pointermove", { bubbles: true, clientX: 12, clientY: 8 }),
    );
  });
}

describe("small faces do not track the pointer", () => {
  it("adds no scroll or resize listener and ignores the pointer", () => {
    const add = vi.spyOn(window, "addEventListener");
    mount(
      <BotFace
        noTrack
        shape="circle"
        color="#3fbf7f"
        status="idle"
        lookAt={{ x: 4, y: 4 }}
      />,
    );
    const types = add.mock.calls.map((c) => String(c[0]));
    expect(types).not.toContain("scroll");
    expect(types).not.toContain("resize");
    const svg = face();
    pointAt(svg);
    expect(svg.classList.contains("is-tracking")).toBe(false);
  });

  it("keeps pointer tracking and the caret listeners on a large face", () => {
    const add = vi.spyOn(window, "addEventListener");
    mount(<BotFace shape="circle" color="#3fbf7f" status="idle" lookAt={{ x: 4, y: 4 }} />);
    const types = add.mock.calls.map((c) => String(c[0]));
    expect(types).toContain("scroll");
    expect(types).toContain("resize");
    expect(add.mock.calls.some((c) => c[0] === "scroll" && c[2] === true)).toBe(true);
  });

  it("marks a large face is-tracking when the pointer moves", () => {
    mount(<BotFace shape="circle" color="#3fbf7f" status="idle" />);
    const svg = face();
    expect(svg.classList.contains("is-tracking")).toBe(false);
    pointAt(svg);
    expect(svg.classList.contains("is-tracking")).toBe(true);
  });

  it("forwards noTrack through Avatar", () => {
    mount(<Avatar noTrack id="ada" name="ada" shape="circle" color="#3fbf7f" />);
    const svg = face();
    pointAt(svg);
    expect(svg.classList.contains("is-tracking")).toBe(false);
    act(() => root?.render(<Avatar id="ada" name="ada" shape="circle" color="#3fbf7f" />));
    const large = face();
    pointAt(large);
    expect(large.classList.contains("is-tracking")).toBe(true);
  });
});
