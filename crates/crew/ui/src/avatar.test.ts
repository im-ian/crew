import { SHAPES, SHAPE_NAMES, SWATCHES } from "crew-avatar";
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import {
  AVATAR_SHAPES,
  AVATAR_SHAPE_GROUPS,
  LEGACY_SHAPES,
  AVATAR_SWATCHES,
  hashedFace,
  isAvatarShape,
  resolveFace,
} from "./avatar";
import { EN, KO, type MessageKey } from "./locales";

describe("avatar shapes", () => {
  it("puts every shape the picker offers in exactly one group", () => {
    const grouped = AVATAR_SHAPE_GROUPS.flatMap((g) => [...g.shapes]);
    expect(new Set(grouped).size).toBe(grouped.length);
    expect([...grouped].sort()).toEqual([...AVATAR_SHAPES].sort());
  });

  it("has a drawing in crew-avatar for every shape, including the ones the picker dropped", () => {
    for (const shape of [...AVATAR_SHAPES, ...LEGACY_SHAPES]) {
      expect(Object.keys(SHAPES), shape).toContain(shape);
      expect(SHAPES[shape].markup, shape).toContain("<");
    }
  });

  it("offers every shape crew-avatar draws, and keeps the older ones valid", () => {
    expect([...AVATAR_SHAPES, ...LEGACY_SHAPES].sort()).toEqual([...SHAPE_NAMES].sort());
    for (const shape of SHAPE_NAMES) expect(isAvatarShape(shape), shape).toBe(true);
  });

  it("lists the picker's groups in order", () => {
    expect(AVATAR_SHAPE_GROUPS.map((g) => g.key)).toEqual([
      "shapes", "jobs", "things", "bubbles", "nature", "pixel",
    ]);
  });

  it("gives a shape that has its own color that color when none is chosen", () => {
    expect(resolveFace("bot", "parchment", null).color).toBe(SHAPES.parchment.color);
    expect(resolveFace("bot", "parchment", "#4da3ff").color).toBe("#4da3ff");
  });

  it("keeps the swatches the picker offers", () => {
    expect(AVATAR_SWATCHES).toEqual([...SWATCHES]);
    expect(AVATAR_SWATCHES.slice(0, 10)).toEqual([
      "#ff8a3d", "#4da3ff", "#2ec4b6", "#8e8e93", "#ff5a5a",
      "#7dcc5e", "#ff7aad", "#9b7dff", "#ffb347", "#3a3a3c",
    ]);
  });

  it("keeps a bot's face from drifting when it is saved without a color", () => {
    expect(resolveFace("bot", "star", "#ABC")).toEqual({ shape: "star", color: "#aabbcc" });
    expect(resolveFace("bot", "banana", "red")).toEqual(hashedFace("bot"));
    expect(resolveFace(undefined, null, null)).toEqual(hashedFace("agent"));
    expect(resolveFace("bot", "puffy", " #ff8a3d ")).toEqual({ shape: "puffy", color: "#ff8a3d" });
  });

  it("keeps a saved face on a shape the picker no longer offers", () => {
    for (const shape of LEGACY_SHAPES) {
      expect(isAvatarShape(shape)).toBe(true);
      expect(resolveFace("bot", shape, "#ff8a3d").shape).toBe(shape);
    }
    expect(AVATAR_SHAPES as readonly string[]).not.toContain("cookie");
    expect(isAvatarShape("banana")).toBe(false);
  });

  it("keeps the money shapes together in things", () => {
    const things = AVATAR_SHAPE_GROUPS.find((g) => g.key === "things")!.shapes;
    const money = [
      "money-bag",
      "coin-stack",
      "coin",
      "gold-bar",
      "wallet",
      "credit-card",
      "banknote",
      "receipt",
    ] as const;
    const at = things.indexOf(money[0]);
    expect(things.slice(at, at + money.length)).toEqual([...money]);
    const names: Record<(typeof money)[number], MessageKey> = {
      "money-bag": "face.shape.moneyBag",
      "coin-stack": "face.shape.coinStack",
      coin: "face.shape.coin",
      "gold-bar": "face.shape.goldBar",
      wallet: "face.shape.wallet",
      "credit-card": "face.shape.creditCard",
      banknote: "face.shape.banknote",
      receipt: "face.shape.receipt",
    };
    const ko: Record<(typeof money)[number], string> = {
      "money-bag": "돈주머니",
      "coin-stack": "동전 더미",
      coin: "동전",
      "gold-bar": "금괴",
      wallet: "지갑",
      "credit-card": "신용카드",
      banknote: "지폐",
      receipt: "영수증",
    };
    const en: Record<(typeof money)[number], string> = {
      "money-bag": "Money bag",
      "coin-stack": "Coin stack",
      coin: "Coin",
      "gold-bar": "Gold bar",
      wallet: "Wallet",
      "credit-card": "Credit card",
      banknote: "Banknote",
      receipt: "Receipt",
    };
    for (const shape of money) {
      expect(things.indexOf(shape), shape).toBe(at + money.indexOf(shape));
      expect(KO[names[shape]], shape).toBe(ko[shape]);
      expect(EN[names[shape]], shape).toBe(en[shape]);
    }
  });

  it("keeps the face a bot gets from its name", () => {
    // Taken from before the new shapes. Adding a shape must not reshuffle bots
    // that were never customized.
    const before: [string, string, string][] = [
      ["impl", "rounded-square", "#3a3a3c"],
      ["review", "rounded-square", "#8e8e93"],
      ["design", "pentagon", "#4da3ff"],
      ["brief", "teardrop", "#ffb347"],
      ["infra", "star", "#ffb347"],
      ["laya", "rounded-square", "#2ec4b6"],
      ["crew-mvswe6s4", "diamond", "#8e8e93"],
      ["bot-mviu7jiz", "teardrop", "#7dcc5e"],
      ["245-mvsvat2h", "pill", "#ff5a5a"],
      ["agent", "pentagon", "#ff5a5a"],
    ];
    for (const [id, shape, color] of before) {
      expect(hashedFace(id), id).toEqual({ shape, color });
    }
  });

  it("keeps the eyes inside the shape's box", () => {
    for (const shape of AVATAR_SHAPES) {
      const { box, eyes } = SHAPES[shape];
      expect(eyes.x, shape).toBeGreaterThan(box.x);
      expect(eyes.x, shape).toBeLessThan(box.x + box.w);
      expect(eyes.y, shape).toBeGreaterThan(box.y);
      expect(eyes.y, shape).toBeLessThan(box.y + box.h);
    }
  });

  it("paints through currentColor, with only black or white tints besides", () => {
    // A mark may darken or lighten the body (craters, the ghost half) but never
    // bring a color of its own, so a bot's color still decides the whole face.
    // The compass needle is the one fixed accent.
    const ACCENTS: Record<string, string[]> = { compass: ["#ff5a5a"] };
    for (const shape of AVATAR_SHAPES) {
      const { markup } = SHAPES[shape];
      expect(markup, shape).toContain("currentColor");
      const fixed = markup.match(/#[0-9a-f]{3,8}\b|\b(?:rgb|hsl)a?\(/gi) ?? [];
      for (const color of fixed) {
        expect(["#000", "#fff", ...(ACCENTS[shape] ?? [])], `${shape} ${color}`).toContain(color.toLowerCase());
      }
    }
  });

  it("moves the sun, moons and blossom with crew-avatar's own stylesheet", () => {
    const css = readFileSync(new URL("./styles.css", import.meta.url), "utf8");
    expect(css).toContain('@import "crew-avatar/crew-avatar.css";');
    // The package owns every `crew-cel-*` rule; Crew keeps no copy that could drift.
    expect(css).not.toMatch(/\.crew-cel-|@keyframes crew-cel-/);
    const pkg = readFileSync(
      new URL("../node_modules/crew-avatar/dist/crew-avatar.css", import.meta.url),
      "utf8",
    );
    for (const shape of AVATAR_SHAPES) {
      for (const cls of SHAPES[shape].markup.match(/crew-cel-[\w-]+/g) ?? []) {
        expect(pkg, `${shape} ${cls}`).toContain(`.${cls}`);
      }
    }
  });
});
