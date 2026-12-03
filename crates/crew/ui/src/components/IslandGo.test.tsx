/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { IslandNotice } from "../island";
import type { AgentInfo } from "../types";
import { Island } from "./Island";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  delete (window as { __CREW_WEB__?: boolean }).__CREW_WEB__;
});

const bot = (id: string, name: string) => ({ id, name, status: "idle" }) as unknown as AgentInfo;
const agents = [bot("arch", "설계자"), bot("dev", "개발자")];
const row = (seq: number, botId: string, kind: IslandNotice["kind"]): IslandNotice =>
  ({ seq, stays: true, piled: false, kind, botId }) as IslandNotice;
const folded = (seq: number, botId: string, kind: IslandNotice["kind"]): IslandNotice =>
  ({ seq, stays: true, piled: true, kind, botId }) as IslandNotice;

function island(notices: IslandNotice[]) {
  mount(
    <Island
      notices={notices}
      agents={agents}
      onOpenBot={() => {}}
      onClose={() => {}}
      onClearPile={() => {}}
      onHold={() => {}}
      onRelease={() => {}}
    />,
  );
}

const keys = () => [...document.querySelectorAll(".island-key")];

describe("the Go shortcut's hint on a row", () => {
  it("sits on a row's Go when that row is the notice the key takes", () => {
    island([row(9, "arch", "question"), folded(8, "dev", "success")]);
    expect(keys()).toHaveLength(1);
    expect(keys()[0].textContent).toBe("⌘G");
    expect(keys()[0].closest(".island")?.textContent).toContain("설계자");
  });

  it("sits on one Go only: a fresh success row yields to an older question in the pile", () => {
    island([row(9, "dev", "success"), folded(8, "arch", "question")]);
    expect(keys()).toHaveLength(1);
    // The pile (the question) wears it, not the success row.
    const pile = keys()[0].closest(".island-pile");
    expect(pile?.textContent).toContain("설계자");
    expect(document.querySelectorAll(".island-go")).toHaveLength(2);
  });

  it("is left off on the phone page", () => {
    (window as { __CREW_WEB__?: boolean }).__CREW_WEB__ = true;
    island([row(9, "arch", "question")]);
    expect(document.querySelectorAll(".island-go")).toHaveLength(1);
    expect(keys()).toHaveLength(0);
  });
});
