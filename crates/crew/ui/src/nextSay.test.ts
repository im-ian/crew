import { describe, expect, it } from "vitest";
import { ghostRest, habitual, pickSuggestion } from "./nextSay";
import type { ChatMessage } from "./types";

let n = 0;
const user = (text: string, more: Partial<ChatMessage> = {}): ChatMessage => ({
  id: `u${++n}`,
  role: "user",
  from: "user",
  text,
  ts: n,
  ...more,
});
const bot = (text: string): ChatMessage => ({ id: `b${++n}`, role: "assistant", from: "a", text, ts: n });

describe("pickSuggestion", () => {
  it("takes the bot's own line first", () => {
    expect(pickSuggestion("  머지해줘 ", [user("확인"), user("확인")])).toBe("머지해줘");
  });
  it("falls back to the line the user sends most", () => {
    expect(pickSuggestion(null, [user("확인"), bot("x"), user("확인"), user("머지해줘")])).toBe("확인");
  });
  it("offers nothing when nothing repeats", () => {
    expect(pickSuggestion(undefined, [user("하나"), user("둘")])).toBeNull();
  });
});

describe("habitual", () => {
  it("skips long, multi-line, mention and answer lines", () => {
    const long = "가".repeat(61);
    expect(
      habitual([
        user(long),
        user(long),
        user("a\nb"),
        user("a\nb"),
        user("@bot 확인"),
        user("@bot 확인"),
        user("A안", { answer: true }),
        user("A안", { answer: true }),
      ]),
    ).toBeNull();
  });
  it("takes the newer of two equally common lines", () => {
    expect(habitual([user("가"), user("가"), user("나"), user("나")])).toBe("나");
  });
});

describe("ghostRest", () => {
  it("shows the whole line on an empty box", () => {
    expect(ghostRest("머지해줘", "")).toBe("머지해줘");
  });
  it("continues what is typed", () => {
    expect(ghostRest("머지해줘", "머")).toBe("지해줘");
  });
  it("hides when the typing differs or is already the whole line", () => {
    expect(ghostRest("머지해줘", "배")).toBeNull();
    expect(ghostRest("머지해줘", "머지해줘")).toBeNull();
  });
});
