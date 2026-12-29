import { describe, expect, it } from "vitest";
import { clearSpan, clearTickMs, nestSubs } from "./subBots";
import type { AgentInfo } from "./types";

const row = (id: string, madeBy?: string) => ({
  id,
  agent: { id, sub: madeBy ? { made_by: madeBy } : undefined } as AgentInfo,
});
const shape = (items: ReturnType<typeof nestSubs<ReturnType<typeof row>>>) =>
  items.map(({ item, nest }) => (nest ? `${item.id}:${nest}` : item.id));

describe("sub bots in a group", () => {
  it("sit right under the bot that made them, in the group's order", () => {
    const items = [row("lead"), row("dev"), row("kid1", "lead"), row("des"), row("kid2", "lead")];
    expect(shape(nestSubs(items))).toEqual(["lead", "kid1:mid", "kid2:last", "dev", "des"]);
  });

  it("stay where they are when their maker is in another group or gone", () => {
    const items = [row("dev"), row("kid", "lead"), row("des")];
    expect(shape(nestSubs(items))).toEqual(["dev", "kid", "des"]);
  });

  it("follow a maker that comes after them, and never nest under a nested one", () => {
    expect(shape(nestSubs([row("kid", "dev"), row("dev")]))).toEqual(["dev", "kid:last"]);
    // A file that says a sub bot made one: drawn without a chain.
    expect(shape(nestSubs([row("a"), row("b", "a"), row("c", "b")]))).toEqual(["a", "b:last", "c"]);
    // A bot that names itself is not its own sub bot.
    expect(shape(nestSubs([row("self", "self")]))).toEqual(["self"]);
  });

  it("never nest the group's lead, even when it began as a sub bot", () => {
    const items = [row("lead", "maker"), row("maker"), row("kid", "lead"), row("dev")];
    expect(shape(nestSubs(items, "lead"))).toEqual(["lead", "kid:last", "maker", "dev"]);
  });
});

describe("when a resting sub bot is cleared away", () => {
  const now = 1_800_000_000_000;
  const min = 60_000;
  const hour = 60 * min;
  const day = 24 * hour;
  it("rounds up, and never says a shorter time than is left", () => {
    expect(clearSpan(now + 18 * min, now)).toEqual({ kind: "min", n: 18 });
    expect(clearSpan(now + 17 * min + 1, now)).toEqual({ kind: "min", n: 18 });
    expect(clearSpan(now + 61_000, now)).toEqual({ kind: "min", n: 2 });
    expect(clearSpan(now + 60_000, now)).toEqual({ kind: "min", n: 1 });
    expect(clearSpan(now + 59_999, now)).toEqual({ kind: "soon" });
    expect(clearSpan(now - 5_000, now)).toEqual({ kind: "soon" });
    expect(clearSpan(null, now)).toBeNull();
    expect(clearSpan(undefined, now)).toBeNull();
    expect(clearSpan(now + hour, now)).toEqual({ kind: "hour", n: 1 });
    expect(clearSpan(now + 90 * min, now)).toEqual({ kind: "hour", n: 2 });
    expect(clearSpan(now + 5 * hour, now)).toEqual({ kind: "hour", n: 5 });
    expect(clearSpan(now + day - 1, now)).toEqual({ kind: "hour", n: 24 });
    expect(clearSpan(now + day, now)).toEqual({ kind: "day", n: 1 });
    expect(clearSpan(now + 3 * day, now)).toEqual({ kind: "day", n: 3 });
    expect(clearSpan(now + 3 * day + 1, now)).toEqual({ kind: "day", n: 4 });
  });

  it("does not tick every minute when days are left", () => {
    expect(clearTickMs(now + 18 * min, now)).toBe(15_000);
    expect(clearTickMs(now + 3 * day, now)).toBeGreaterThan(60_000);
    expect(clearTickMs(now + 5 * hour, now)).toBeGreaterThan(60_000);
  });
});
