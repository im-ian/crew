/**
 * @vitest-environment happy-dom
 */
import { afterEach, describe, expect, it, vi } from "vitest";
import { isTypeToQuoteKey, loadTypeToQuote, saveTypeToQuote, type TypeToQuoteKey } from "./typeToQuote";

afterEach(() => {
  localStorage.clear();
  vi.restoreAllMocks();
});

describe("typeToQuote setting", () => {
  it("stays off until this window turns it on", () => {
    expect(loadTypeToQuote()).toBe(false);
    localStorage.setItem("crew.typeToQuote", "off");
    expect(loadTypeToQuote()).toBe(false);
    localStorage.setItem("crew.typeToQuote", "yes");
    expect(loadTypeToQuote()).toBe(false);
    saveTypeToQuote(true);
    expect(localStorage.getItem("crew.typeToQuote")).toBe("on");
    expect(loadTypeToQuote()).toBe(true);
    saveTypeToQuote(false);
    expect(loadTypeToQuote()).toBe(false);
  });

  it("ignores storage that throws", () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("private");
    });
    expect(loadTypeToQuote()).toBe(false);
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("private");
    });
    expect(() => saveTypeToQuote(true)).not.toThrow();
  });
});

describe("isTypeToQuoteKey", () => {
  const yes: TypeToQuoteKey[] = [
    { key: "a" },
    { key: "A" },
    { key: "안" },
    { key: "1" },
    { key: "!" },
    { key: "Process" },
    { key: "Process", keyCode: 229, isComposing: true },
    { key: "r", keyCode: 229, isComposing: true },
  ];
  const no: TypeToQuoteKey[] = [
    { key: "a", metaKey: true },
    { key: "c", ctrlKey: true },
    { key: "a", altKey: true },
    { key: "Escape" },
    { key: "ArrowLeft" },
    { key: "ArrowRight" },
    { key: "Tab" },
    { key: "Enter" },
    { key: " " },
    { key: "Backspace" },
    { key: "Delete" },
    { key: "F5" },
    { key: "Home" },
    { key: "Process", metaKey: true, keyCode: 229 },
  ];

  it("accepts a character, including the first jamo, and refuses the rest", () => {
    for (const key of yes) expect(isTypeToQuoteKey(key), JSON.stringify(key)).toBe(true);
    for (const key of no) expect(isTypeToQuoteKey(key), JSON.stringify(key)).toBe(false);
  });
});
