import { describe, expect, it } from "vitest";
import { deliveryFrom, replyStarted, sendSteers } from "./deliveryPref";
import type { ChatMessage } from "./types";

describe("deliveryFrom", () => {
  it("interrupts unless queue was saved", () => {
    expect(deliveryFrom(null)).toBe("interrupt");
    expect(deliveryFrom("")).toBe("interrupt");
    expect(deliveryFrom("interrupt")).toBe("interrupt");
    expect(deliveryFrom("nope")).toBe("interrupt");
    expect(deliveryFrom("queue")).toBe("queue");
  });
});

describe("sendSteers", () => {
  it("queues a normal send, and the shortcut still cuts in", () => {
    expect(sendSteers(false, "queue", true)).toBe(false);
    expect(sendSteers(true, "queue", true)).toBe(true);
  });

  it("cuts in on a normal send when interrupt is the default", () => {
    expect(sendSteers(false, "interrupt", true)).toBe(true);
    expect(sendSteers(true, "interrupt", true)).toBe(true);
  });

  it("waits for a bot that only watches background work, unless the shortcut cuts in", () => {
    expect(sendSteers(false, "interrupt", true, true)).toBe(false);
    expect(sendSteers(true, "interrupt", true, true)).toBe(true);
    expect(sendSteers(false, "queue", true, true)).toBe(false);
  });

  it("does not steer once the bot is idle", () => {
    expect(sendSteers(true, "interrupt", false)).toBe(false);
    expect(sendSteers(false, "queue", false)).toBe(false);
  });
});

describe("a reply already coming out", () => {
  const row = (over: Partial<ChatMessage>) =>
    ({ id: Math.random().toString(), role: "system", from: "crew", text: "x", ts: 1, ...over }) as ChatMessage;
  const asked = row({ role: "user", from: "user" });
  const reply = row({ role: "assistant", from: "a" });
  const tool = row({ kind: "tool", from: "Bash" });

  it("is not cut into by the setting, only by the shortcut", () => {
    expect(sendSteers(false, "interrupt", true, false, true)).toBe(false);
    expect(sendSteers(true, "interrupt", true, false, true)).toBe(true);
    expect(sendSteers(false, "interrupt", true, false, false)).toBe(true);
  });

  it("has started once the bot wrote under the line it is on", () => {
    expect(replyStarted([asked], "a")).toBe(false);
    expect(replyStarted([reply, asked], "a")).toBe(false);
    expect(replyStarted([reply, asked, tool], "a")).toBe(false);
    expect(replyStarted([asked, reply], "a")).toBe(true);
  });

  it("goes on under tool rows, notices and waiting lines", () => {
    const landed = [
      tool,
      row({ kind: "sent" }),
      row({ kind: "handoff", from: "b" }),
      row({ kind: "progress", from: "b" }),
      row({ role: "assistant", from: "remote" }),
      row({ role: "user", from: "user", queued: true }),
      row({ role: "user", from: "user", optimistic: true }),
    ];
    expect(replyStarted([asked, reply, ...landed], "a")).toBe(true);
    expect(replyStarted([asked, ...landed], "a")).toBe(false);
  });

  it("starts over at a teammate's tell or a routine", () => {
    expect(replyStarted([reply, row({ kind: "received", from: "b" })], "a")).toBe(false);
    expect(replyStarted([reply, row({ kind: "routine", from: "daily" })], "a")).toBe(false);
  });
});
