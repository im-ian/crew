/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { botTint, contrast } from "./botTint";
import { WhoLabel } from "./components/WhoButton";
import { translate } from "./i18n";
import type { AgentInfo } from "./types";

vi.mock("./LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1]) => translate("ko", key);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

/** `[light, dark]` of what a tint paints. */
function themes(color: string): [string, string] {
  const tint = botTint(color);
  const pair = /^light-dark\((#\w{6}), (#\w{6})\)$/.exec(tint);
  return pair ? [pair[1], pair[2]] : [tint, tint];
}

it("lifts black and near-black off the dark page, and leaves them on white", () => {
  for (const color of ["#000000", "#3a3a3c", "#1e2a5a"]) {
    const [light, dark] = themes(color);
    expect(light).toBe(color);
    expect(contrast(dark, "#19191b")).toBeGreaterThanOrEqual(4.5);
  }
});

it("deepens white and near-white on the light page, and leaves them on dark", () => {
  for (const color of ["#ffffff", "#f2f2f2", "#ffcc37"]) {
    const [light, dark] = themes(color);
    expect(dark).toBe(color);
    expect(contrast(light, "#ffffff")).toBeGreaterThanOrEqual(3);
  }
});

it("leaves a colour that reads on both pages as it is", () => {
  for (const color of ["#8e8e93", "#9b7dff", "#5e5ce6", "#4da3ff", "#64d2ff"]) expect(botTint(color)).toBe(color);
  expect(botTint("tomato")).toBe("tomato");
});

it("is what a bot's name is painted with", () => {
  const bot = { id: "g", name: "G", cli: "claude", status: "idle", avatar_color: "#000000" } as unknown as AgentInfo;
  const host = document.createElement("div");
  const root = createRoot(host);
  act(() => root.render(<WhoLabel agent={bot} who="G" />));
  expect(host.querySelector<HTMLElement>(".who-label")!.style.getPropertyValue("--who-color")).toBe(botTint("#000000"));
  act(() => root.unmount());
});
