/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

const getSharedMemory = vi.fn<() => Promise<string>>();
const setSharedMemory = vi.fn<(text: string, base: string) => Promise<boolean>>();
vi.mock("../api", () => ({
  api: {
    getSharedMemory: () => getSharedMemory(),
    setSharedMemory: (text: string, base: string) => setSharedMemory(text, base),
  },
  errMsg: (e: unknown) => String(e),
}));

import { SharedMemorySettings } from "./SharedMemorySettings";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

async function mount() {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(<SharedMemorySettings active />);
  });
}
const box = () => host!.querySelector<HTMLTextAreaElement>("#shared-memory")!;
const save = () => Array.from(host!.querySelectorAll("button")).find((b) => b.textContent === "저장")!;
async function type(value: string) {
  await act(async () => {
    const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!;
    set.call(box(), value);
    box().dispatchEvent(new Event("input", { bubbles: true }));
  });
}

beforeEach(() => {
  getSharedMemory.mockReset();
  setSharedMemory.mockReset();
});
afterEach(async () => {
  await act(async () => root?.unmount());
  host?.remove();
});

describe("SharedMemorySettings", () => {
  it("loads the notes, counts them, and saves over what it loaded", async () => {
    getSharedMemory.mockResolvedValue("규칙 하나");
    setSharedMemory.mockResolvedValue(true);
    await mount();
    expect(box().value).toBe("규칙 하나");
    expect(host!.textContent).toContain("5자");
    expect(save().disabled).toBe(true);
    await type("규칙 둘");
    expect(save().disabled).toBe(false);
    await act(async () => save().click());
    expect(setSharedMemory).toHaveBeenCalledWith("규칙 둘", "규칙 하나");
    expect(host!.querySelector('[role="status"]')).not.toBeNull();
    expect(save().disabled).toBe(true);
  });

  it("loads the newest notes and keeps what was typed when a bot edited first", async () => {
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    getSharedMemory.mockResolvedValueOnce("old").mockResolvedValue("bot added");
    setSharedMemory.mockResolvedValue(false);
    await mount();
    await type("mine");
    await act(async () => save().click());
    expect(box().value).toBe("bot added");
    expect(host!.querySelector('[role="alert"]')?.textContent).toContain("복사해 둘 수 있어요");
    expect(host!.querySelector(".set-box .shared-memory-bar")).not.toBeNull();
    expect(host!.querySelector(".set-row.is-untitled")).not.toBeNull();
    await act(async () => host!.querySelector<HTMLButtonElement>(".copy-btn")!.click());
    expect(writeText).toHaveBeenCalledWith("mine");
  });

  it("keeps the typed notes when a bot cleared them first", async () => {
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    getSharedMemory.mockResolvedValueOnce("old").mockResolvedValue("");
    setSharedMemory.mockResolvedValue(false);
    await mount();
    await type("mine");
    await act(async () => save().click());
    expect(box().value).toBe("");
    expect(host!.querySelector('[role="alert"]')?.textContent).toContain("복사해 둘 수 있어요");
    await act(async () => host!.querySelector<HTMLButtonElement>(".copy-btn")!.click());
    expect(writeText).toHaveBeenCalledWith("mine");
  });
});
