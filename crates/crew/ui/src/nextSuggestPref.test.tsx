/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";

const get = vi.fn();
vi.mock("./api", () => ({ api: { getNextSuggest: () => get(), setNextSuggest: vi.fn() } }));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it("is read again when the window comes back, so a change from another device shows", async () => {
  const { useNextSuggest } = await import("./nextSuggestPref");
  let seen: boolean | null = null;
  function Probe() {
    seen = useNextSuggest()[0];
    return null;
  }
  get.mockResolvedValue(true);
  const host = document.createElement("div");
  const root = createRoot(host);
  await act(async () => root.render(<Probe />));
  expect(seen).toBe(true);
  get.mockResolvedValue(false);
  await act(async () => {
    window.dispatchEvent(new Event("focus"));
  });
  expect(seen).toBe(false);
  act(() => root.unmount());
});
