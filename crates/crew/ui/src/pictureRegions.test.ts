import { describe, expect, it, vi } from "vitest";
import { clientToImagePx, paintRegions, placeRegionPop, regionBox, regionLift, regionNote, spanBox, splitRegionNote, markedDataUrl } from "./pictureRegions";

const box = { left: 0, top: 0, width: 200, height: 100 };
const natural = { width: 400, height: 200 };

describe("clientToImagePx", () => {
  it("maps a point on the fitted picture into its own pixels", () => {
    expect(clientToImagePx(box, natural, 0, 0, 0)).toEqual({ x: 0, y: 0 });
    expect(clientToImagePx(box, natural, 100, 50, 0)).toEqual({ x: 200, y: 100 });
    expect(clientToImagePx(box, natural, 200, 100, 0)).toEqual({ x: 400, y: 200 });
  });

  it("misses a point outside the picture", () => {
    expect(clientToImagePx(box, natural, 240, 10, 0)).toBeNull();
  });

  it("follows a half turn, so the visual top-left is the picture's bottom-right", () => {
    expect(clientToImagePx(box, natural, 0, 0, 2)).toEqual({ x: 400, y: 200 });
    expect(clientToImagePx(box, natural, 200, 100, 2)).toEqual({ x: 0, y: 0 });
  });
});

describe("regionBox", () => {
  it("drops a click that never became a box", () => {
    expect(regionBox({ x: 10, y: 10 }, { x: 11, y: 12 })).toBeNull();
  });

  it("normalises a drag that runs up and left", () => {
    expect(regionBox({ x: 50.4, y: 40.4 }, { x: 10.2, y: 8.2 })).toEqual({ x: 10, y: 8, w: 40, h: 32 });
    expect(spanBox({ x: 1, y: 1 }, { x: 1.2, y: 1.2 })).toEqual({ x: 1, y: 1, w: 0, h: 0 });
  });
});

describe("regionNote", () => {
  it("lists the picture's size and each box, then the marked copy", () => {
    expect(regionNote(400, 200, [{ x: 10, y: 20, w: 30, h: 40 }], "/tmp/marked.png")).toBe(
      "image 400x200\n1: x=10 y=20 w=30 h=40\nmarked: /tmp/marked.png",
    );
  });

  it("keeps words, a blank line, and a line that starts like the machine's", () => {
    const text = "한 줄\n\nmarked: 글\n```\n끝";
    const note = regionNote(400, 200, [{ x: 1, y: 2, w: 3, h: 4, n: 4, text }, { x: -2, y: 0, w: 3, h: 4, n: 7, text: "  " }], "/tmp/marked.png");
    expect(note).toBe("image 400x200\n4: x=1 y=2 w=3 h=4\n````\n" + text + "\n````\n7: x=-2 y=0 w=3 h=4\nmarked: /tmp/marked.png");
    expect(splitRegionNote(note)).toEqual({
      note: {
        width: 400,
        height: 200,
        count: 2,
        boxes: [
          { n: 4, x: 1, y: 2, w: 3, h: 4, text },
          { n: 7, x: -2, y: 0, w: 3, h: 4, text: "" },
        ],
        marked: "/tmp/marked.png",
        raw: note,
      },
      body: "",
    });
    const withWords = `${note}\n\n전체적으로`;
    expect(splitRegionNote(withWords).body).toBe("전체적으로");
    expect(splitRegionNote("image 3x4\n\nhello").note).toBeNull();
    expect(splitRegionNote("image 10x10\n1: x=0 y=0 w=1 h=1\n```\n안 닫힘\nmarked: /x").note).toBeNull();
  });
});

describe("placeRegionPop", () => {
  const view = { left: 0, top: 0, right: 800, bottom: 600 };
  const pop = { width: 264, height: 40 };
  const place = (box: { left: number; top: number; right: number; bottom: number }, phone = false, limitBottom = 900) =>
    placeRegionPop({ box, view, pop, phone, screenRight: phone ? 390 : 800, limitBottom });

  it("opens on the first side that has the room", () => {
    expect(place({ left: 100, top: 80, right: 200, bottom: 160 })).toEqual({ side: "right", left: 214, top: 80 });
    expect(place({ left: 700, top: 80, right: 780, bottom: 160 })).toEqual({ side: "left", left: 426, top: 80 });
    expect(place({ left: 10, top: 10, right: 790, bottom: 80 })).toEqual({ side: "below", left: 10, top: 90 });
    expect(place({ left: 10, top: 540, right: 790, bottom: 590 })).toEqual({ side: "above", left: 10, top: 488 });
  });

  it("pins a phone's note to the screen and stays above the keyboard", () => {
    expect(place({ left: 40, top: 100, right: 200, bottom: 180 }, true, 500)).toEqual({ side: "below", left: 40, top: 190 });
    expect(place({ left: 40, top: 100, right: 200, bottom: 180 }, true, 200)).toEqual({ side: "above", left: 40, top: 44 });
    expect(regionLift(400, 40, 500)).toBe(0);
    expect(regionLift(480, 40, 500)).toBe(38);
  });
});

describe("paintRegions", () => {
  it("draws each box and its number on the top-right corner", () => {
    const rects: number[][] = [];
    const text: string[] = [];
    const ctx = {
      lineWidth: 0,
      strokeStyle: "",
      fillStyle: "",
      font: "",
      textAlign: "left" as CanvasTextAlign,
      textBaseline: "alphabetic" as CanvasTextBaseline,
      lineJoin: "miter" as CanvasLineJoin,
      strokeRect(x: number, y: number, w: number, h: number) {
        rects.push([x, y, w, h]);
      },
      beginPath() {},
      arc() {},
      fill() {},
      fillText(value: string) {
        text.push(value);
      },
    };
    paintRegions(ctx as unknown as CanvasRenderingContext2D, [
      { x: 10, y: 20, w: 30, h: 40 },
      { x: 1, y: 2, w: 3, h: 4 },
    ], 400, 200);
    expect(rects).toHaveLength(2);
    expect(text).toEqual(["1", "2"]);
    expect(ctx.strokeStyle).toBe("#3b82f6");
  });
});

describe("markedDataUrl", () => {
  it("shrinks only the copy of a photo too large for a phone's canvas, boxes with it", () => {
    const drawn: number[][] = [];
    const ctx = { drawImage: (_: unknown, ...at: number[]) => drawn.push(at), strokeRect() {}, beginPath() {}, arc: (x: number, y: number) => drawn.push([x, y]), fill() {}, fillText() {} };
    const canvas = { width: 0, height: 0, getContext: () => ctx, toDataURL: () => "data:image/png;base64,AA==" };
    vi.stubGlobal("document", { createElement: () => canvas });
    markedDataUrl({} as CanvasImageSource, [{ x: 0, y: 0, w: 8192, h: 0 }], 8192, 8192);
    expect([canvas.width, canvas.height]).toEqual([4096, 4096]);
    expect(drawn).toEqual([[0, 0, 4096, 4096], [4096, 0]]);
    vi.unstubAllGlobals();
  });
});
