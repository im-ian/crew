/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo } from "../types";
import { Composer } from "./Composer";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

const drag = vi.hoisted(() => ({
  onDrop: null as
    | null
    | ((event: { payload: { type: string; paths: string[]; position: { x: number; y: number } } }) => void),
}));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: async (
      cb: (event: { payload: { type: string; paths: string[]; position: { x: number; y: number } } }) => void,
    ) => {
      drag.onDrop = cb;
      return () => {
        drag.onDrop = null;
      };
    },
  }),
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

beforeEach(() => {
  drag.onDrop = null;
  vi.stubGlobal("requestAnimationFrame", (fn: FrameRequestCallback) => {
    fn(0);
    return 0;
  });
  (window as unknown as { __TAURI_INTERNALS__: { convertFileSrc: (path: string) => string } }).__TAURI_INTERNALS__ = {
    convertFileSrc: (path: string) => `asset://localhost${path}`,
  };
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
});

const bots = [{ id: "a", name: "개발자", status: "idle", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo];

describe("a file dropped on the composer", () => {
  it("previews the path Finder gave, so a name that contains %20 stays that name", async () => {
    mount(
      <Composer agents={bots} selected="a" selectedKind="agent" placeholder="메시지" onSend={vi.fn(async () => true)} />,
    );
    for (let i = 0; i < 20 && !drag.onDrop; i++) {
      await act(async () => {
        await new Promise((r) => setTimeout(r, 0));
      });
    }
    expect(drag.onDrop).not.toBeNull();
    await act(async () => {
      drag.onDrop?.({ payload: { type: "drop", paths: ["/tmp/a%20b.png"], position: { x: 1, y: 1 } } });
    });
    for (let i = 0; i < 20 && !document.querySelector(".attach-photo img"); i++) {
      await act(async () => {
        await new Promise((r) => setTimeout(r, 0));
      });
    }
    expect(document.querySelector(".attach-photo img")?.getAttribute("src")).toBe("asset://localhost/tmp/a%20b.png");
  });
});
