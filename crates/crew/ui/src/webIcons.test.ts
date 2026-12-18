import { existsSync, readFileSync } from "node:fs";
import { inflateSync } from "node:zlib";
import { describe, expect, it } from "vitest";

// The phone's home screen icon. iOS fills any see-through pixel and then lays its own
// rounded mask on top, so an icon with its own rounded corners showed a pale rim there.
// The icons a launcher masks must be opaque squares, navy to the edge.
const pub = (f: string) => new URL(`../public/${f}`, import.meta.url);

type Png = { width: number; height: number; colorType: number; chunks: string[]; topLeft: number[] };

function readPng(file: URL): Png {
  const buf = readFileSync(file);
  expect(buf.subarray(0, 8).toString("hex")).toBe("89504e470d0a1a0a");
  const chunks: string[] = [];
  const idat: Buffer[] = [];
  let width = 0, height = 0, colorType = -1, depth = 0;
  for (let at = 8; at < buf.length; ) {
    const len = buf.readUInt32BE(at);
    const type = buf.toString("latin1", at + 4, at + 8);
    const data = buf.subarray(at + 8, at + 8 + len);
    chunks.push(type);
    if (type === "IHDR") {
      width = data.readUInt32BE(0);
      height = data.readUInt32BE(4);
      depth = data[8];
      colorType = data[9];
    }
    if (type === "IDAT") idat.push(data);
    at += 12 + len;
  }
  expect(depth).toBe(8);
  // Every filter leaves the first pixel of the first row as it is stored.
  const raw = inflateSync(Buffer.concat(idat));
  const channels = colorType === 6 ? 4 : 3;
  return { width, height, colorType, chunks, topLeft: [...raw.subarray(1, 1 + channels)] };
}

const NAVY = [0x1a, 0x1f, 0x36];

describe("web app icons", () => {
  for (const [file, size] of [
    ["icons/apple-touch-icon.png", 180],
    ["icons/icon-maskable-192.png", 192],
    ["icons/icon-maskable-512.png", 512],
  ] as const) {
    it(`${file} is an opaque ${size}px square, navy at the corner`, () => {
      const png = readPng(pub(file));
      expect([png.width, png.height]).toEqual([size, size]);
      // Truecolor without alpha, and no tRNS: no pixel can be see-through.
      expect(png.colorType).toBe(2);
      expect(png.chunks).not.toContain("tRNS");
      png.topLeft.forEach((v, i) => expect(Math.abs(v - NAVY[i]), `channel ${i}`).toBeLessThanOrEqual(2));
    });
  }

  it("names the home screen icon and the maskable icons", () => {
    const html = readFileSync(new URL("../index.html", import.meta.url), "utf8");
    expect(html).toContain('<link rel="apple-touch-icon" sizes="180x180" href="./icons/apple-touch-icon.png" />');
    const manifest = JSON.parse(readFileSync(pub("manifest.webmanifest"), "utf8")) as {
      icons: { src: string; sizes: string; purpose: string }[];
    };
    const maskable = manifest.icons.filter((i) => i.purpose === "maskable");
    expect(maskable.map((i) => i.sizes).sort()).toEqual(["192x192", "512x512"]);
    for (const i of manifest.icons) expect(existsSync(pub(i.src)), i.src).toBe(true);
  });
});
