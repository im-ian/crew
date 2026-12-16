/**
 * @vitest-environment happy-dom
 */
import { act, useRef } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useStepHeight } from "./choiceHeight";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;
let heights: Record<number, number> = {};
let animate: ReturnType<typeof vi.fn>;
let showing = 0;
let current: { onfinish?: () => void; oncancel?: () => void; cancel: ReturnType<typeof vi.fn> } | undefined;

function Steps({ step }: { step: number }) {
  const ref = useRef<HTMLDivElement>(null);
  useStepHeight(ref, step);
  return <div ref={ref} id="steps" />;
}

const steps = () => document.getElementById("steps")!;

async function show(step: number) {
  showing = step;
  await act(async () => root?.render(<Steps step={step} />));
}

beforeEach(() => {
  heights = { 0: 120, 1: 480, 2: 120 };
  current = undefined;
  animate = vi.fn(() => {
    current = { cancel: vi.fn() };
    return current;
  });
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  // The box measures as the step in front: there is no layout here, so say so.
  Element.prototype.getBoundingClientRect = function () {
    return { height: this.id === "steps" ? (heights[showing] ?? 0) : 0 } as DOMRect;
  };
  Element.prototype.animate = animate as unknown as typeof Element.prototype.animate;
  window.matchMedia = ((q: string) => ({ matches: false, media: q })) as typeof window.matchMedia;
});
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  document.body.innerHTML = "";
});

describe("the height of a question card across its steps", () => {
  it("does not move on the first showing", async () => {
    await show(0);
    expect(animate).not.toHaveBeenCalled();
  });

  it("slides from the old height to the new one when the step turns", async () => {
    await show(0);
    // The first showing has set what the box measures; the next step is taller.
    await show(0);
    await show(1);
    expect(animate).toHaveBeenCalledTimes(1);
    expect(animate.mock.calls[0][0]).toEqual([{ height: "120px" }, { height: "480px" }]);
    expect(steps().style.overflow).toBe("hidden");
    await act(async () => current?.onfinish?.());
    expect(steps().style.overflow).toBe("");
  });

  it("slides back down to a shorter step", async () => {
    await show(1);
    await show(1);
    await show(2);
    expect(animate.mock.calls[0][0]).toEqual([{ height: "480px" }, { height: "120px" }]);
  });

  it("does not move between steps of one height", async () => {
    heights = { 0: 200, 1: 200 };
    await show(0);
    await show(0);
    await show(1);
    expect(animate).not.toHaveBeenCalled();
  });

  it("drops the one running when another turn comes", async () => {
    await show(0);
    await show(0);
    await show(1);
    const first = current!;
    await show(2);
    expect(first.cancel).toHaveBeenCalled();
    expect(animate).toHaveBeenCalledTimes(2);
  });

  it("asks for no motion with reduced motion", async () => {
    window.matchMedia = ((q: string) => ({ matches: true, media: q })) as typeof window.matchMedia;
    await show(0);
    await show(0);
    await show(1);
    expect(animate).not.toHaveBeenCalled();
  });
});
