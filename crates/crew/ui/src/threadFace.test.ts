import { describe, expect, it } from "vitest";
import { sameSpeakerIds, threadFaceId, type FaceLine } from "./threadFace";

function line(partial: Partial<FaceLine> & Pick<FaceLine, "id" | "role" | "from">): FaceLine {
  return partial;
}

describe("threadFaceId", () => {
  it("uses the latest line from this bot", () => {
    const messages = [
      line({ id: "a1", role: "assistant", from: "bot" }),
      line({ id: "u", role: "user", from: "user" }),
      line({ id: "a2", role: "assistant", from: "bot" }),
    ];
    expect(threadFaceId(messages, "bot", null)).toBe("a2");
  });

  it("skips a line that waits, or that belongs beside the thread", () => {
    const messages = [
      line({ id: "a1", role: "assistant", from: "bot" }),
      line({ id: "note", role: "assistant", from: "bot", peer: "other" }),
      line({ id: "q", role: "assistant", from: "bot", queued: true }),
    ];
    expect(threadFaceId(messages, "bot", null)).toBe("a1");
  });

  it("gives the spot to the typing row", () => {
    const messages = [line({ id: "a1", role: "assistant", from: "bot" })];
    expect(threadFaceId(messages, "bot", "working-bot")).toBe("working-bot");
  });

  it("is empty until the bot has spoken", () => {
    expect(threadFaceId([], "bot", null)).toBeNull();
    expect(threadFaceId([], null, null)).toBeNull();
  });
});

describe("sameSpeakerIds", () => {
  it("marks the lines that follow one from the same speaker", () => {
    const lines = [
      { id: "r1", from: "rev" },
      { id: "r2", from: "rev" },
      { id: "a1", from: "a" },
      { id: "r3", from: "rev" },
      { id: "r4", from: "rev" },
    ];
    expect([...sameSpeakerIds(lines)]).toEqual(["r2", "r4"]);
  });

  it("starts again after a row that is not a line", () => {
    const lines = [{ id: "r1", from: "rev" }, null, { id: "r2", from: "rev" }];
    expect(sameSpeakerIds(lines).size).toBe(0);
  });
});
