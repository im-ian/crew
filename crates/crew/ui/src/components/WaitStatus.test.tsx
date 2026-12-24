/**
 * @vitest-environment happy-dom
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo } from "../types";
import { WaitStatus } from "./WaitingOn";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
if (!("ResizeObserver" in globalThis)) {
  (globalThis as { ResizeObserver?: unknown }).ResizeObserver = class {
    observe() {}
    disconnect() {}
  };
}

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
});

const bot = (id: string, name: string, over: Partial<AgentInfo> = {}) =>
  ({ id, name, status: "working", cmd: [], cwd: "", routines: [], ...over }) as unknown as AgentInfo;
const agents = [bot("dev", "개발자"), bot("des", "디자이너"), bot("qa", "QA")];
const status = () => document.querySelector<HTMLElement>(".head-status.is-waiting")!;

describe("the chat header's wait", () => {
  it("shows the dots and a chip for each bot, and no '기다리는 중 N' or its dot", () => {
    mount(<WaitStatus ids={["dev", "des", "qa"]} agents={agents} />);
    expect(status().classList.contains("is-quiet")).toBe(true);
    expect(status().querySelector(".head-status-text")).toBeNull();
    expect(status().querySelectorAll(".wait-chip")).toHaveLength(3);
    expect(status().querySelector(".wait-relay")).not.toBeNull();
    // A reader still hears what it is.
    expect(status().querySelector(".sr-only")?.textContent).toBe("기다리는 중 3");
  });

  it("says one bot without a count", () => {
    mount(<WaitStatus ids={["dev"]} agents={agents} />);
    expect(status().querySelector(".sr-only")?.textContent).toBe("기다리는 중");
  });

  it("keeps the line when a bot it waits on is asking the user: that is something to do", () => {
    const asking = [bot("dev", "개발자", { asking: true }), agents[1]];
    mount(<WaitStatus ids={["dev", "des"]} agents={asking} />);
    expect(status().classList.contains("is-quiet")).toBe(false);
    expect(status().querySelector(".head-status-text")?.textContent).toBe("개발자가 사용자 답을 기다리는 중");
    expect(status().querySelector(".sr-only")).toBeNull();
  });

  it("drops the dot only in the quiet header, and keeps room before the dots, in CSS", () => {
    const css = readFileSync(resolve(__dirname, "../styles.css"), "utf8");
    expect(css).toMatch(/\.head-status\.is-waiting\.is-quiet::before\s*\{\s*display:\s*none/);
    expect(css).toMatch(
      /\.head-identity \.head-status\.is-waiting::before,\s*\.head-identity \.head-status\.is-waiting\.is-quiet \.wait-relay\s*\{\s*margin-left:\s*var\(--space-8\)/,
    );
    expect(css).toMatch(/\.head-identity \.head-status:has\(\+ \.head-status\.is-waiting\)\s*\{\s*flex:\s*0 1 auto/);
  });

  it("takes the rest of the line in the header only, so a list row keeps its preview beside the status", () => {
    const css = readFileSync(resolve(__dirname, "../styles.css"), "utf8");
    expect(css).toMatch(/\.head-identity \.head-status\.is-waiting\s*\{\s*flex:\s*1 1 0/);
    expect(css.match(/^\.head-status\.is-waiting\s*\{[^}]*\}/m)?.[0]).not.toMatch(/flex/);
  });
});

describe("a lead's chips on a computer", () => {
  it("say they open beside this chat", () => {
    mount(<WaitStatus ids={["dev"]} agents={agents} onOpen={() => {}} beside="right" failed={[]} />);
    expect(document.querySelector("button.wait-chip")?.getAttribute("aria-label")).toBe("개발자 기다리는 중. 누르면 오른쪽에 열어요.");
    act(() => root?.unmount());
    document.body.innerHTML = "";
    mount(<WaitStatus ids={["dev"]} agents={agents} onOpen={() => {}} beside="other" failed={["dev"]} />);
    expect(document.querySelector("button.wait-chip")?.getAttribute("aria-label")).toBe("개발자 답 없이 실패. 누르면 옆 칸에 열어요.");
  });
});
