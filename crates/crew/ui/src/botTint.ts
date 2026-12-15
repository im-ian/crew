import { normalizeHex } from "crew-avatar";

/**
 * The page each theme draws on (`--bg` in styles.css), the end a colour is
 * mixed toward to stand out of it, the contrast under which it is too faint,
 * and the contrast it is then brought to. Light leaves more alone: the bright
 * swatches still read on white.
 */
const DARK = { page: "#19191b", toward: 255, faint: 3, clear: 4.5 };
const LIGHT = { page: "#ffffff", toward: 0, faint: 1.6, clear: 3 };

function rgb(hex: string): number[] {
  return [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
}

function luminance(channels: number[]): number {
  const [r, g, b] = channels.map((c) => {
    const v = c / 255;
    return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** WCAG contrast of two `#rrggbb` colours, 1 to 21. */
export function contrast(a: string, b: string): number {
  const [low, high] = [luminance(rgb(a)), luminance(rgb(b))].sort((x, y) => x - y);
  return (high + 0.05) / (low + 0.05);
}

function standOut(hex: string, theme: typeof DARK): string {
  if (contrast(hex, theme.page) >= theme.faint) return hex;
  let out = hex;
  for (let step = 1; step <= 20 && contrast(out, theme.page) < theme.clear; step++) {
    out =
      "#" +
      rgb(hex)
        .map((c) => Math.round(c + ((theme.toward - c) * step) / 20))
        .map((c) => c.toString(16).padStart(2, "0"))
        .join("");
  }
  return out;
}

/**
 * A bot's colour as its glows and its name draw it: itself, unless it would
 * sink into the page, as black does on dark and white on light. `light-dark()`
 * takes the one for the theme the element sits in.
 */
export function botTint(color: string): string {
  const hex = normalizeHex(color)?.toLowerCase();
  if (!hex) return color;
  const light = standOut(hex, LIGHT);
  const dark = standOut(hex, DARK);
  return light === hex && dark === hex ? color : `light-dark(${light}, ${dark})`;
}
