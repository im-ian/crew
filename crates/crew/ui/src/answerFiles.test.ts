/**
 * @vitest-environment happy-dom
 */
import { describe, expect, it, vi } from "vitest";

vi.mock("./web", () => ({
  isWeb: () => true,
  UPLOAD_LIMIT: 100 * 1024 * 1024,
  webUpload: vi.fn(async (_f: Blob, name: string) => `/h/uploads/20261130-${name}`),
  uploadFailure: () => ({ error: "x" }),
}));
vi.mock("./api", () => ({ api: { saveUpload: vi.fn() } }));

import { carriedFiles, fileExt, MAX_FILE_BYTES, uploadAnswerFiles } from "./answerFiles";

const file = (name: string, type: string, size = 10) => {
  const f = new File([new Uint8Array(1)], name, { type });
  Object.defineProperty(f, "size", { value: size });
  return f;
};

describe("files on a question card's answer", () => {
  it("takes any kind of file, and a picture as a picture", async () => {
    const { files, refused } = await uploadAnswerFiles(
      [file("a.png", "image/png"), file("b.pdf", "application/pdf"), file("c.zip", "application/zip", MAX_FILE_BYTES + 1)],
      0,
    );
    expect(files.map((f) => [f.path, f.image, f.size])).toEqual([
      ["/h/uploads/20261130-a.png", true, 10],
      ["/h/uploads/20261130-b.pdf", false, 10],
    ]);
    expect(refused).toEqual([{ name: "c.zip", why: "tooLarge" }]);
  });

  it("stops at six on one answer", async () => {
    const { files, refused } = await uploadAnswerFiles([file("a.txt", "text/plain"), file("b.txt", "text/plain")], 5);
    expect(files).toHaveLength(1);
    expect(refused).toEqual([{ name: "b.txt", why: "tooMany" }]);
  });

  it("names a file by its extension", () => {
    expect(fileExt("보고서.pdf")).toBe("PDF");
    expect(fileExt("archive.tar.gz")).toBe("GZ");
    expect(fileExt("README")).toBe("FILE");
    expect(carriedFiles(null)).toEqual([]);
  });
});
