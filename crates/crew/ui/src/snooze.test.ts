import { describe, expect, it } from "vitest";
import { isSnoozed, snoozeAt, snoozeChoices, snoozeWords } from "./snooze";

describe("snooze", () => {
  const mon = new Date(2026, 10, 30, 14, 10);

  it("offers an hour, this evening and tomorrow morning", () => {
    const got = snoozeChoices(mon, "ko");
    expect(got.map((c) => c.key)).toEqual(["hour", "evening", "morning"]);
    expect(got[0].at).toBe("오후 3:10");
    expect(got[0].when).toBe("오늘 오후 3:10");
    expect(got[1].when).toBe("오늘 오후 6:00");
    expect(got[2].when).toBe("내일 오전 9:00");
    expect(got[2].at).toBe("12월 1일 (화) 오전 9:00");
    expect(new Date(got[2].until).getHours()).toBe(9);
  });

  it("drops this evening from five", () => {
    expect(snoozeChoices(new Date(2026, 10, 30, 17, 5), "ko").map((c) => c.key)).toEqual(["hour", "morning"]);
  });

  it("names a later day by its date", () => {
    expect(snoozeWords(snoozeAt("2026-12-04", "10:00"), mon, "ko")).toBe("12월 4일 (금) 오전 10:00");
    expect(snoozeWords(snoozeAt("2026-12-01", "10:00"), mon, "en")).toBe("tomorrow 10:00 AM");
  });

  it("is put off only while its time is ahead", () => {
    const now = mon.getTime();
    expect(isSnoozed({ state: "pending", snoozed_until: now + 1 }, now)).toBe(true);
    expect(isSnoozed({ state: "pending", snoozed_until: now - 1 }, now)).toBe(false);
    expect(isSnoozed({ state: "answered", snoozed_until: now + 1 }, now)).toBe(false);
  });
});
