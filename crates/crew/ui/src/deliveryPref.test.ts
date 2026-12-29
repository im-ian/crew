import { describe, expect, it } from "vitest";
import { deliveryFrom, sendSteers, steerFor } from "./deliveryPref";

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

describe("a reply coming out", () => {
  it("is not cut into by the setting, only by the shortcut", () => {
    expect(sendSteers(false, "interrupt", true, false, true)).toBe(false);
    expect(sendSteers(true, "interrupt", true, false, true)).toBe(true);
    expect(sendSteers(false, "interrupt", true, false, false)).toBe(true);
  });
});

describe("a bot compacting its session", () => {
  it("is not cut into by the setting, only by the shortcut", () => {
    expect(sendSteers(false, "interrupt", true, false, false, true)).toBe(false);
    expect(sendSteers(true, "interrupt", true, false, false, true)).toBe(true);
    expect(sendSteers(false, "queue", true, false, false, true)).toBe(false);
  });
});

describe("a bot with a subagent running", () => {
  it("is not cut into by the setting, only by the shortcut", () => {
    expect(sendSteers(false, "interrupt", true, false, false, false, true)).toBe(false);
    expect(sendSteers(true, "interrupt", true, false, false, false, true)).toBe(true);
    expect(sendSteers(false, "queue", true, false, false, false, true)).toBe(false);
  });
});

describe("a cut-in", () => {
  it("keeps the send order unless the shortcut asked for it", () => {
    expect(steerFor(false, true)).toBe("in-order");
    expect(steerFor(true, true)).toBe(true);
    expect(steerFor(false, false)).toBe(false);
  });
});
