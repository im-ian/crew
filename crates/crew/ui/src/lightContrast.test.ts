import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// Vitest stubs a CSS import, so read the file the build ships.
const source = readFileSync(new URL("./styles.css", import.meta.url), "utf8");
const block = (re: RegExp) => source.match(re)?.[0] ?? "";
const light = block(/^html\[data-theme="light"\] \{[^}]*\}/m);
const dark = block(/^:root \{[^}]*\}/m);

function token(name: string): string {
  const m = light.match(new RegExp(`\\n\\s*${name}:\\s*([^;]+);`));
  if (!m) throw new Error(`light theme has no ${name}`);
  return m[1].trim();
}

type Rgb = [number, number, number];
const hex = (h: string): Rgb => {
  const m = h.match(/^#([0-9a-f]{6})$/i);
  if (!m) throw new Error(`not a #rrggbb color: ${h}`);
  return [0, 2, 4].map((i) => parseInt(m[1].slice(i, i + 2), 16)) as Rgb;
};
const color = (name: string): Rgb => hex(token(name));
/** `color-mix(in srgb, a p%, b)` on opaque colors. */
const mix = (a: Rgb, p: number, b: Rgb): Rgb => a.map((v, i) => v * p + b[i] * (1 - p)) as Rgb;
const lum = (c: Rgb) => {
  const [r, g, b] = c.map((v) => {
    const s = v / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const ratio = (a: Rgb, b: Rgb) => {
  const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
};
const pct = (name: string) => parseFloat(token(name)) / 100;

describe("light theme", () => {
  it("keeps the ink and both secondary greys at AA (4.5:1) on every surface text sits on", () => {
    const ink = color("--ink");
    const elevated = color("--elevated");
    const surfaces: Record<string, Rgb> = {
      "--bg": color("--bg"),
      "--rail": color("--rail"),
      "--group": color("--group"),
      "--group-hover": color("--group-hover"),
      "--group-active": color("--group-active"),
      "--hover": color("--hover"),
      "--active": color("--active"),
      "--field": color("--field"),
      "--elevated": elevated,
      "--menu": color("--menu"),
      "--chip": color("--chip"),
      "--chip-hover": color("--chip-hover"),
      "--bubble-them": color("--bubble-them"),
      "--pre-bg": color("--pre-bg"),
      "--track": mix(ink, 0.06, elevated),
      "--track-deep": mix(ink, 0.03, elevated),
      "option row": mix(ink, pct("--option-mix"), elevated),
      "option row hover": mix(ink, pct("--option-mix-hover"), elevated),
    };
    // The light block spells the wells as these mixes; if it changes them, change them here.
    expect(token("--track")).toBe("color-mix(in srgb, var(--ink) 6%, var(--elevated))");
    expect(token("--track-deep")).toBe("color-mix(in srgb, var(--ink) 3%, var(--elevated))");
    const low: string[] = [];
    for (const text of ["--ink", "--muted", "--faint"])
      for (const [name, bg] of Object.entries(surfaces)) {
        const r = ratio(color(text), bg);
        if (r < 4.5) low.push(`${text} on ${name}: ${r.toFixed(2)}`);
      }
    expect(low).toEqual([]);
  });

  it("keeps the sidebar's status words and unread clock at AA on every row surface", () => {
    const ink = color("--ink");
    const bg = color("--bg");
    const lead = color("--lead");
    const working = color("--working");
    // The light block spells the waiting word's colour as this mix.
    expect(token("--wait-ink")).toBe("color-mix(in srgb, var(--lead) 40%, var(--ink))");
    const waitInk = mix(lead, 0.4, ink);
    const low: string[] = [];
    for (const name of ["--rail", "--group", "--hover", "--active", "--group-hover", "--group-active"]) {
      const row = color(name);
      const checks: [string, Rgb, Rgb][] = [
        ["sub word", mix(ink, 0.78, bg), mix(ink, 0.09, row)],
        ["stopped word", ink, mix(ink, 0.12, row)],
        ["waiting word", waitInk, mix(lead, 0.22, row)],
        ["unread clock", mix(working, 0.75, ink), row],
        ["folded group's count", mix(working, 0.75, ink), row],
      ];
      for (const [what, fg, back] of checks) {
        const r = ratio(fg, back);
        if (r < 4.5) low.push(`${what} on ${name}: ${r.toFixed(2)}`);
      }
    }
    expect(low).toEqual([]);
    // The CSS spells the same mixes.
    for (const rule of [
      "color-mix(in srgb, var(--ink) 78%, var(--bg))",
      "color-mix(in srgb, var(--lead) 22%, transparent)",
      "color-mix(in srgb, var(--working) 75%, var(--ink))",
    ])
      expect(source).toContain(rule);
  });

  it("lays no grey on a much darker grey: the sidebar and its group layer stay pale", () => {
    // The old theme read as grey: a #efefef sidebar holding #e6e6e6 groups and #f0f0f0 balloons.
    for (const name of ["--rail", "--group", "--bubble-them", "--elevated", "--pre-bg"])
      expect(lum(color(name)), name).toBeGreaterThan(lum(hex("#e9e9e9")));
    expect(token("--bg")).toBe("#ffffff");
  });

  it("lightens the option rows through a token only the light theme sets", () => {
    for (const sel of [".choice-option", ".acct-row"]) {
      const rule = block(new RegExp(`^\\${sel} \\{[^}]*\\}`, "m"));
      expect(rule, sel).toContain("color-mix(in srgb, var(--ink) var(--option-mix, 6%), var(--elevated))");
    }
    expect(source).toContain("button.choice-option:hover:not(:disabled),");
    expect(source).toContain(".acct-row:hover:not(:disabled) { background: color-mix(in srgb, var(--ink) var(--option-mix-hover, 10%), var(--elevated)); }");
    // Dark keeps its 6% and 10% through the fallbacks.
    expect(dark).not.toContain("--option-mix");
  });
});
