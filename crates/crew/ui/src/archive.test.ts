import { describe, expect, it } from "vitest";
import { dayOf, previewKind, shownKind, type ArchiveItem, type ArchiveKind } from "./archive";

const item = (kind: ArchiveKind, path?: string): ArchiveItem => ({
  key: path ?? "https://x.dev/a", section: path ? "files" : "links", kind, title: "a", where: "x", path, ts: 1, msgId: "1", agent: "bot-a",
});

describe("dayOf", () => {
  it("puts a time in today, this week, or before", () => {
    const now = new Date(2026, 10, 20, 15).getTime();
    expect(dayOf(new Date(2026, 10, 20, 1).getTime(), now)).toBe("today");
    expect(dayOf(new Date(2026, 10, 16).getTime(), now)).toBe("week");
    expect(dayOf(new Date(2026, 10, 1).getTime(), now)).toBe("older");
  });
});

describe("previewKind", () => {
  it("opens a picture, a clip, or a sound in Crew's preview", () => {
    expect(previewKind(item("image", "/tmp/a.png"))).toBe("image");
    expect(previewKind(item("file", "/tmp/clip.mp4"))).toBe("video");
    expect(previewKind(item("file", "/tmp/song.mp3"))).toBe("audio");
  });

  it("leaves a document and a link to their own app", () => {
    expect(previewKind(item("text", "/tmp/notes.md"))).toBeNull();
    expect(previewKind(item("link"))).toBeNull();
  });
});

describe("shownKind", () => {
  it("follows GitHub when an issue address is a PR", () => {
    expect(shownKind(item("issue"), { kind: "pr" })).toBe("pr");
    expect(shownKind(item("issue"), undefined)).toBe("issue");
    expect(shownKind(item("doc"), { kind: "pr" })).toBe("doc");
  });
});
