/**
 * @vitest-environment happy-dom
 */
import { describe, expect, it, vi } from "vitest";

vi.mock("./web", () => ({
  isWeb: () => true,
  webUpload: vi.fn(async (_f: Blob, name: string) => `/h/uploads/20261130-${name}`),
  uploadFailure: () => ({ error: "x" }),
}));
vi.mock("./api", () => ({ api: { saveUpload: vi.fn() } }));

import { carriedFiles, MAX_PHOTO_BYTES, uploadAnswerPhotos } from "./answerPhotos";

const file = (name: string, type: string, size = 10) => {
  const f = new File([new Uint8Array(1)], name, { type });
  Object.defineProperty(f, "size", { value: size });
  return f;
};

describe("photos on a question card's answer", () => {
  it("uploads pictures and refuses the rest by name and why", async () => {
    const { photos, refused } = await uploadAnswerPhotos(
      [file("a.png", "image/png"), file("b.pdf", "application/pdf"), file("c.jpg", "image/jpeg", MAX_PHOTO_BYTES + 1)],
      0,
    );
    expect(photos.map((p) => p.path)).toEqual(["/h/uploads/20261130-a.png"]);
    expect(refused).toEqual([
      { name: "b.pdf", why: "notImage" },
      { name: "c.jpg", why: "tooLarge" },
    ]);
  });

  it("stops at six on one answer", async () => {
    const { photos, refused } = await uploadAnswerPhotos([file("a.png", "image/png"), file("b.png", "image/png")], 5);
    expect(photos).toHaveLength(1);
    expect(refused).toEqual([{ name: "b.png", why: "tooMany" }]);
  });

  it("reads the files a paste or a drop carries", () => {
    expect(carriedFiles(null)).toEqual([]);
  });
});
