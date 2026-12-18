import { describe, expect, it } from "vitest";
import { minutesToClear, nestSubs } from "./subBots";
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
  it("rounds the minutes up, and says soon under a minute", () => {
    expect(minutesToClear(now + 18 * 60_000, now)).toBe(18);
    expect(minutesToClear(now + 17 * 60_000 + 1, now)).toBe(18);
    expect(minutesToClear(now + 61_000, now)).toBe(2);
    expect(minutesToClear(now + 60_000, now)).toBe(1);
    expect(minutesToClear(now + 59_999, now)).toBe(0);
    expect(minutesToClear(now - 5_000, now)).toBe(0);
    expect(minutesToClear(null, now)).toBeNull();
    expect(minutesToClear(undefined, now)).toBeNull();
  });
});
