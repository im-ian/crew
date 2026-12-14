import { describe, expect, it } from "vitest";
import { expectsAnswer, HIDDEN_POLL_MS, pollPace } from "./pollPace";
import type { AgentInfo, ChatMessage } from "./types";

const bot = (over: Partial<AgentInfo> = {}) =>
  ({ id: "dev", name: "개발자", status: "idle", cmd: [], cwd: "", routines: [], ...over }) as unknown as AgentInfo;
const line = (over: Partial<ChatMessage> = {}) =>
  ({ id: "u1", role: "user", from: "user", text: "해 줘", ts: 1, ...over }) as ChatMessage;

describe("expectsAnswer", () => {
  it("waits fast for a bot about to take the user's line", () => {
    expect(expectsAnswer(line(), bot())).toBe(true);
  });

  it("does not for a line no turn is about to take", () => {
    expect(expectsAnswer(line({ role: "assistant" }), bot())).toBe(false);
    expect(expectsAnswer(line({ queued: true }), bot())).toBe(false);
    expect(expectsAnswer(line(), bot({ status: "exited" }))).toBe(false);
    expect(expectsAnswer(line(), bot({ asleep: { cli: "claude", until: Date.now() + 60_000 } } as Partial<AgentInfo>))).toBe(false);
    expect(expectsAnswer(line(), null)).toBe(false);
    expect(expectsAnswer(undefined, bot())).toBe(false);
  });
});

describe("pollPace", () => {
  it("asks five times a second while hot, every two seconds otherwise", () => {
    expect(pollPace(true, false)).toEqual({ msgMs: 200, listMs: 200 });
    expect(pollPace(false, false)).toEqual({ msgMs: 2000, listMs: 2000 });
  });

  it("asks seldom from a hidden window, hot or not", () => {
    expect(pollPace(true, true)).toEqual({ msgMs: HIDDEN_POLL_MS, listMs: HIDDEN_POLL_MS });
    expect(pollPace(false, true).msgMs).toBe(HIDDEN_POLL_MS);
  });
});
