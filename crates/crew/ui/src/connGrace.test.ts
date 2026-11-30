import { describe, expect, it } from "vitest";
import { CONN_GRACE_MS, missStreak } from "./connGrace";

describe("missStreak", () => {
  it("lets one missed ping go", () => {
    const s = missStreak();
    expect(s.miss(0, 900)).toBe(false);
  });

  it("says down once the misses have lasted the grace", () => {
    const s = missStreak();
    expect(s.miss(0, 900)).toBe(false);
    expect(s.miss(2000, 2900)).toBe(false);
    expect(s.miss(4000, 4900)).toBe(true);
  });

  it("says down at once when a single ping took the whole grace", () => {
    // A ping that waited out a daemon start that then failed.
    const s = missStreak();
    expect(s.miss(0, CONN_GRACE_MS + 1)).toBe(true);
  });

  it("starts over after an answer", () => {
    const s = missStreak();
    s.miss(0, 900);
    s.ok();
    expect(s.miss(5000, 5900)).toBe(false);
  });
});
