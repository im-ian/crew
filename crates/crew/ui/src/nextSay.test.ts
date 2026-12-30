import { describe, expect, it } from "vitest";
import { habitual, isPutAway, pickSuggestion, putAway } from "./nextSay";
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
    const bots = { suggest: "  머지해줘 ", suggest_id: "m1" };
    expect(pickSuggestion(bots, [user("확인"), user("확인")])).toEqual({ text: "머지해줘", reply: "m1" });
  });
  it("falls back to the line the user sends most", () => {
    const rows = [user("확인"), bot("x"), user("확인"), user("머지해줘")];
    expect(pickSuggestion({ suggest: null }, rows)).toEqual({ text: "확인", reply: null });
  });
  it("offers nothing when nothing repeats", () => {
    expect(pickSuggestion({}, [user("하나"), user("둘")])).toBeNull();
  });
});

describe("putAway", () => {
  it("keeps a chat's last reply and all its frequent lines", () => {
    const one = { text: "머지해줘", reply: "m1" };
    putAway("agent:x", one);
    putAway("agent:x", { text: "확인", reply: null });
    putAway("agent:x", { text: "계속", reply: null });
    expect(isPutAway("agent:x", one)).toBe(true);
    expect(isPutAway("agent:x", { ...one, reply: "m2" })).toBe(false);
    expect(isPutAway("agent:x", { text: "확인", reply: null })).toBe(true);
    expect(isPutAway("agent:x", { text: "계속", reply: null })).toBe(true);
    expect(isPutAway("agent:y", one)).toBe(false);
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
