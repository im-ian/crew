import { describe, expect, it } from "vitest";
import { ESCAPE_LAYERS, escapeLayerOpen, escapeLayerSelector, previewTakesEscape } from "./escapeLayer";

describe("escape layers", () => {
  it("covers the sheets Escape closes", () => {
    const selector = escapeLayerSelector();
    for (const layer of [".modal.open", ".overlay.open", ".img-preview", ".peek-room"]) {
      expect(ESCAPE_LAYERS).toContain(layer);
      expect(selector).toContain(layer);
    }
  });

  it("is open only when one of those layers is in the tree", () => {
    const root = (found: boolean) => ({
      querySelector(selector: string) {
        expect(selector).toContain(".img-preview");
        return found ? {} : null;
      },
    });
    expect(escapeLayerOpen(root(true))).toBe(true);
    expect(escapeLayerOpen(root(false))).toBe(false);
  });
});

describe("an Escape over the picture preview", () => {
  const root = (up: boolean) => ({ querySelector: () => (up ? {} : null) });
  const esc = { key: "Escape", defaultPrevented: false };

  it("is the preview's while it is up, so no panel behind it closes too", () => {
    expect(previewTakesEscape(esc, root(true))).toBe(true);
    expect(previewTakesEscape(esc, root(false))).toBe(false);
    expect(previewTakesEscape({ ...esc, key: "k" }, root(true))).toBe(false);
  });

  it("is still the preview's when it closed before the app heard the key", () => {
    expect(previewTakesEscape({ ...esc, defaultPrevented: true }, root(false))).toBe(true);
  });
});
