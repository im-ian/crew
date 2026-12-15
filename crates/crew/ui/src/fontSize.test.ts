/**
 * @vitest-environment happy-dom
 */
import { afterEach, describe, expect, it } from "vitest";
import {
  applyFontSize,
  applyLeading,
  applyWeight,
  applyTracking,
  commitMetric,
  FONT_PX,
  fontPxOf,
  fontScale,
  formatMetric,
  LEADING,
  loadWeight,
  saveWeight,
  leadingOf,
  loadFontSize,
  saveFontSize,
  snapMetric,
  storedFontSize,
  storedWeight,
  TRACKING,
  trackingOf,
  WEIGHT,
  weightOf,
} from "./fontSize";

function fakeRoot() {
  const props = new Map<string, string>();
  return {
    props,
    style: {
      setProperty: (name: string, value: string | null) => {
        props.set(name, value ?? "");
      },
      removeProperty: (name: string) => {
        const was = props.get(name) ?? "";
        props.delete(name);
        return was;
      },
    },
  };
}

afterEach(() => {
  localStorage.clear();
});

describe("fontPxOf", () => {
  it("reads a saved px and the old named steps", () => {
    expect(fontPxOf("15")).toBe(15);
    expect(fontPxOf("15.5")).toBe(15.5);
    expect(fontPxOf("small")).toBe(13);
    expect(fontPxOf("default")).toBe(15);
    expect(fontPxOf("large")).toBe(17);
    expect(fontPxOf("larger")).toBe(19);
  });

  it("uses 15 when the stored value is missing or not a number", () => {
    expect(fontPxOf(null)).toBe(15);
    expect(fontPxOf("")).toBe(15);
    expect(fontPxOf("huge")).toBe(15);
  });

  it("snaps a number that is outside 11 to 24", () => {
    expect(fontPxOf("9")).toBe(11);
    expect(fontPxOf("30")).toBe(24);
    expect(fontPxOf("15.25")).toBe(15.5);
  });
});

describe("tracking and leading", () => {
  it("keep 0 and 1.5 until a number is stored", () => {
    expect(trackingOf(null)).toBe(0);
    expect(trackingOf("wide")).toBe(0);
    expect(leadingOf("")).toBe(1.5);
    expect(weightOf(null)).toBe(400);
    expect(weightOf("heavy")).toBe(400);
    expect(weightOf("")).toBe(400);
  });

  it("snap onto their steps", () => {
    expect(trackingOf("0.2")).toBe(0.1);
    expect(trackingOf("-0.2")).toBe(-0.05);
    expect(trackingOf("0.034")).toBe(0.03);
    expect(leadingOf("1.22")).toBe(1.2);
    expect(leadingOf("3")).toBe(2);
    expect(weightOf("250")).toBe(400);
    expect(weightOf("300")).toBe(400);
    expect(weightOf("350")).toBe(400);
    expect(weightOf("450")).toBe(500);
    expect(weightOf("640")).toBe(600);
  });
});

describe("commitMetric", () => {
  it("drops a draft that is not a number and snaps one that is out of range", () => {
    expect(commitMetric("abc", FONT_PX)).toBeNull();
    expect(commitMetric("", FONT_PX)).toBeNull();
    expect(commitMetric("15px", FONT_PX)).toBeNull();
    expect(commitMetric("18", FONT_PX)).toBe(18);
    expect(commitMetric("30", FONT_PX)).toBe(24);
    expect(commitMetric("-0.04", TRACKING)).toBe(-0.04);
    expect(commitMetric("1,25", LEADING)).toBe(1.25);
    expect(commitMetric("500", WEIGHT)).toBe(500);
    expect(commitMetric("300", WEIGHT)).toBe(400);
    expect(commitMetric("450", WEIGHT)).toBe(500);
    expect(commitMetric("bold", WEIGHT)).toBeNull();
  });
});

describe("formatMetric", () => {
  it("prints only the decimals the step needs", () => {
    expect(formatMetric(15, FONT_PX.step)).toBe("15");
    expect(formatMetric(15.5, FONT_PX.step)).toBe("15.5");
    expect(formatMetric(0, TRACKING.step)).toBe("0");
    expect(formatMetric(0.1, TRACKING.step)).toBe("0.1");
    expect(formatMetric(-0.05, TRACKING.step)).toBe("-0.05");
    expect(formatMetric(1.2, LEADING.step)).toBe("1.2");
    expect(formatMetric(2, LEADING.step)).toBe("2");
    expect(formatMetric(400, WEIGHT.step)).toBe("400");
    expect(formatMetric(500, WEIGHT.step)).toBe("500");
  });
});

describe("snapMetric", () => {
  it("stays on the step", () => {
    expect(snapMetric(11.2, FONT_PX.min, FONT_PX.max, FONT_PX.step)).toBe(11);
    expect(snapMetric(11.3, FONT_PX.min, FONT_PX.max, FONT_PX.step)).toBe(11.5);
  });
});

describe("fontScale", () => {
  it("keeps 15px as the scale of 1", () => {
    expect(fontScale(15)).toBe(1);
    expect(fontScale(17)).toBeCloseTo(17 / 15);
  });
});

describe("apply", () => {
  it("sets the scale CSS reads, and clears it at 15px", () => {
    const root = fakeRoot();
    applyFontSize(17, root);
    expect(Number(root.props.get("--chat-scale"))).toBeCloseTo(17 / 15);
    applyFontSize(15, root);
    expect(root.props.has("--chat-scale")).toBe(false);
  });

  it("sets tracking and leading, and clears them at the defaults", () => {
    const root = fakeRoot();
    applyTracking(0.04, root);
    expect(root.props.get("--chat-tracking")).toBe("0.04em");
    applyTracking(0, root);
    expect(root.props.has("--chat-tracking")).toBe(false);
    applyLeading(1.8, root);
    expect(root.props.get("--chat-leading")).toBe("1.8");
    applyLeading(1.5, root);
    expect(root.props.has("--chat-leading")).toBe(false);
  });

  it("shifts every weight off 400, and clears the shift at 400", () => {
    const root = fakeRoot();
    applyWeight(500, root);
    expect(root.props.get("--weight-shift")).toBe("100");
    applyWeight(600, root);
    expect(root.props.get("--weight-shift")).toBe("200");
    applyWeight(400, root);
    expect(root.props.has("--weight-shift")).toBe(false);
  });
});

describe("loadFontSize", () => {
  it("rewrites a named step as px and leaves a number as it is", () => {
    localStorage.setItem("crew.font-size", "large");
    expect(loadFontSize()).toBe(17);
    expect(localStorage.getItem("crew.font-size")).toBe("17");
    expect(storedFontSize()).toBe("17");

    localStorage.setItem("crew.font-size", "default");
    expect(loadFontSize()).toBe(15);
    expect(localStorage.getItem("crew.font-size")).toBeNull();
    expect(storedFontSize()).toBe("15");
  });

  it("saves a number and drops the key at 15px", () => {
    saveFontSize(19);
    expect(localStorage.getItem("crew.font-size")).toBe("19");
    saveFontSize(15);
    expect(localStorage.getItem("crew.font-size")).toBeNull();
  });
});

describe("loadWeight", () => {
  it("saves a weight and drops the key at 400", () => {
    saveWeight(500);
    expect(localStorage.getItem("crew.font-weight")).toBe("500");
    expect(loadWeight()).toBe(500);
    expect(storedWeight()).toBe("500");
    saveWeight(400);
    expect(localStorage.getItem("crew.font-weight")).toBeNull();
    expect(storedWeight()).toBe("400");
  });
});
