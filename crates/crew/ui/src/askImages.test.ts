import { describe, expect, it } from "vitest";
import { byteSize, hasCopy, isTall, missingNote, optionsHaveImages } from "./askImages";

describe("question card pictures", () => {
  it("knows a tall picture by its size", () => {
    expect(isTall({ path: "/a.png", w: 600, h: 1700 })).toBe(true);
    expect(isTall({ path: "/a.png", w: 960, h: 540 })).toBe(false);
    expect(isTall({ path: "/a.heic" })).toBe(false);
  });

  it("draws only a picture the daemon kept", () => {
    expect(hasCopy({ path: "/h/uploads/asks/1/1.png" })).toBe(true);
    expect(hasCopy({ url: "https://x.example/a.png", error: "HTTP 404" })).toBe(false);
    expect(hasCopy(null)).toBe(false);
  });

  it("gives every row a slot once one option has a picture", () => {
    const q = { question: "Q", options: [{ id: "A", label: "a" }, { id: "B", label: "b" }] };
    expect(optionsHaveImages(q)).toBe(false);
    expect(optionsHaveImages({ ...q, options: [q.options[0], { ...q.options[1], image: { path: "/b.png" } }] })).toBe(true);
  });

  it("says cleared only for a done card whose copy is gone", () => {
    expect(missingNote({ path: "/a.png" }, false, true)).toBe("cleared");
    expect(missingNote({ path: "/a.png" }, true, true)).toBe("failed");
    expect(missingNote({ url: "https://x.example/a.png", error: "HTTP 404" }, false, false)).toBe("failed");
  });

  it("reads sizes", () => {
    expect(byteSize(0)).toBe("0 B");
    expect(byteSize(830 * 1024)).toBe("830 KB");
    expect(byteSize(12.44 * 1024 * 1024)).toBe("12 MB");
    expect(byteSize(1.25 * 1024 * 1024)).toBe("1.3 MB");
  });
});
