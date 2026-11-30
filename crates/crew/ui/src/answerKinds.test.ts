import { describe, expect, it } from "vitest";
import {
  checkNumber,
  datetimeAnswer,
  defaultAnswer,
  fieldAnswer,
  isEmail,
  isUrl,
  minuteSteps,
  nights,
  parseTyped,
  readAnswer,
  readDay,
  readShortDay,
  readTime,
  snap,
  splitDatetime,
  splitRange,
} from "./answerKinds";
import type { ChoiceField } from "./types";

const f = (kind: ChoiceField["kind"], extra: Partial<ChoiceField> = {}): ChoiceField => ({ id: "f", label: "L", kind, ...extra });

describe("reading days and times", () => {
  it("says a day and a time in Korean and English", () => {
    expect(readDay("2026-12-20", "ko")).toBe("2026년 12월 20일 (일)");
    expect(readDay("2026-12-20", "en")).toBe("Sun, Dec 20, 2026");
    expect(readShortDay("2026-12-24", "ko")).toBe("12월 24일 (목)");
    expect(readTime("15:30", "ko")).toBe("오후 3:30");
    expect(readTime("00:05", "ko")).toBe("오전 12:05");
    expect(readTime("12:00", "en")).toBe("12:00 PM");
    expect(readDay("2026-02-30", "ko")).toBe("");
  });
  it("counts nights in a range", () => {
    expect(nights("2026-12-24", "2026-12-27")).toBe(3);
    expect(nights("2026-12-31", "2027-01-01")).toBe(1);
  });
});

describe("parseTyped", () => {
  it("takes what a person types for a time, on the step", () => {
    expect(parseTyped("15:30")).toBe("15:30");
    expect(parseTyped("오후 3:30")).toBe("15:30");
    expect(parseTyped("3시 30분")).toBe("03:30");
    expect(parseTyped("오전 12:10")).toBe("00:10");
    expect(parseTyped("3:30 pm")).toBe("15:30");
    expect(parseTyped("9:07", 5)).toBe("09:05");
    expect(parseTyped("9:58", 5)).toBe("10:00");
    expect(parseTyped("25:00")).toBeNull();
    expect(parseTyped("오후 13:00")).toBeNull();
    expect(parseTyped("soon")).toBeNull();
  });
  it("offers minutes on the step", () => {
    expect(minuteSteps(15)).toEqual([0, 15, 30, 45]);
    expect(minuteSteps(5)).toHaveLength(12);
  });
});

describe("answers the bot reads", () => {
  it("gives a date and time with this Mac's offset", () => {
    const v = datetimeAnswer("2026-12-01", "22:00");
    expect(v).toMatch(/^2026-12-01T22:00:00[+-]\d{2}:\d{2}$/);
    expect(splitDatetime(v)).toEqual({ day: "2026-12-01", time: "22:00" });
  });
  it("splits a range and ignores a half one", () => {
    expect(splitRange("2026-12-24/2026-12-27")).toEqual({ a: "2026-12-24", b: "2026-12-27" });
    expect(splitRange("2026-12-24/")).toEqual({ a: "2026-12-24", b: "" });
  });
  it("answers a field left as it opened with its default", () => {
    expect(defaultAnswer(f("slider", { min: "0", max: "100", default: "50" }))).toBe("50");
    expect(defaultAnswer(f("slider", { min: "10", max: "20" }))).toBe("10");
    expect(defaultAnswer(f("number", { default: "3" }))).toBe("3");
    expect(defaultAnswer(f("date", { default: "2026-12-20" }))).toBe("2026-12-20");
    expect(defaultAnswer(f("date", { default: "tomorrow" }))).toBe("");
    expect(fieldAnswer(f("slider", { min: "0", max: "10" }), "")).toBe("0");
    expect(fieldAnswer(f("number", { default: "3" }), "7")).toBe("7");
    expect(fieldAnswer(f("long"), "a\nb\n\n")).toBe("a\nb");
    expect(fieldAnswer({ id: "t", label: "T" }, " hi ")).toBe("hi");
  });
  it("reads an answered field in words", () => {
    expect(readAnswer(f("date"), "2026-12-20", "ko")).toBe("2026년 12월 20일 (일)");
    expect(readAnswer(f("daterange"), "2026-12-24/2026-12-27", "ko")).toBe("12월 24일 (목) – 12월 27일 (일)");
    expect(readAnswer(f("number", { unit: "명" }), "4", "ko")).toBe("4명");
  });
});

describe("checks", () => {
  it("knows a number in its bounds", () => {
    expect(checkNumber("4", 1, 10)).toBe("ok");
    expect(checkNumber("-2.5")).toBe("ok");
    expect(checkNumber("0", 1)).toBe("low");
    expect(checkNumber("11", 1, 10)).toBe("high");
    expect(checkNumber("4a")).toBe("nan");
    expect(checkNumber("")).toBe("empty");
  });
  it("keeps a slider on its step and inside", () => {
    expect(snap(47, 0, 100, 5)).toBe(45);
    expect(snap(120, 0, 100, 5)).toBe(100);
    expect(snap(0.34, 0, 1, 0.1)).toBe(0.3);
  });
  it("knows an address and an email", () => {
    expect(isUrl("https://jthefloor.co")).toBe(true);
    expect(isUrl("http://localhost:3000/x")).toBe(true);
    expect(isUrl("jthefloor.co")).toBe(false);
    expect(isEmail("name@example.com")).toBe(true);
    expect(isEmail("jtf@")).toBe(false);
  });
});
