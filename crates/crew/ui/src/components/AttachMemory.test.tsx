/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { freePreview, uploadAnswerFiles } from "../answerFiles";
import { translate } from "../i18n";
import type { AgentInfo } from "../types";
import { Composer } from "./Composer";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args?: { name?: string }) => (cmd === "save_upload" ? `/w/uploads/${args?.name}` : null)),
  convertFileSrc: (path: string) => `asset://localhost${path}`,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  document.body.innerHTML = "";
  vi.restoreAllMocks();
});

const bots = [{ id: "a", name: "개발자", status: "idle", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo];
const picture = () => new File([new Uint8Array([137, 80, 78, 71])], "shot.png", { type: "image/png" });

describe("an attached picture", () => {
  it("shows the saved file in the chat box, not the base64 it was sent as", async () => {
    const host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
    act(() => root?.render(<Composer agents={bots} selected="a" selectedKind="agent" placeholder="메시지" onSend={vi.fn(async () => true)} />));
    const paste = new Event("paste", { bubbles: true, cancelable: true });
    Object.defineProperty(paste, "clipboardData", { value: { files: [picture()], getData: () => "" } });
    await act(async () => void document.querySelector(".composer-input")!.dispatchEvent(paste));
    await vi.waitFor(() => expect(document.querySelector(".attach-photo img")).not.toBeNull());
    const img = document.querySelector(".attach-photo img")!;
    expect(img.getAttribute("src")).toBe("asset://localhost/w/uploads/shot.png");
    expect(img.getAttribute("decoding")).toBe("async");
    expect(document.body.innerHTML).not.toContain("data:");
  });

  it("is the saved file on a question card too", async () => {
    const { files } = await uploadAnswerFiles([picture()], 0);
    expect(files[0].preview).toBe("asset://localhost/w/uploads/shot.png");
  });

  it("keeps an SVG's own bytes, as its saved name does not say what it is", async () => {
    const svg = new File(["<svg xmlns='http://www.w3.org/2000/svg'/>"], "a.svg", { type: "image/svg+xml" });
    const { files } = await uploadAnswerFiles([svg], 0);
    expect(files[0].preview).toMatch(/^blob:/);
  });

  it("is let go when it was held in memory", () => {
    const free = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
    freePreview("asset://localhost/w/uploads/shot.png");
    freePreview(undefined);
    freePreview("blob:nodedata:1");
    expect(free.mock.calls).toEqual([["blob:nodedata:1"]]);
  });
});
