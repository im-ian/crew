/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, ChatMessage } from "../types";
import { ChatThread } from "./ChatThread";
import { Sidebar } from "./Sidebar";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  const value = { locale: "ko", t };
  return { useLocale: () => value, useT: () => t };
});

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async () => null),
  convertFileSrc: (path: string) => `asset://localhost${encodeURI(path)}`,
}));

// Counted where each is drawn: a row draws its face, a balloon its words.
const faces: Record<string, number> = {};
vi.mock("./Avatar", () => ({
  Avatar: ({ id }: { id: string }) => {
    faces[id] = (faces[id] ?? 0) + 1;
    return <span />;
  },
}));
const words: Record<string, number> = {};
vi.mock("./MdBody", () => ({
  MdBody: ({ text }: { text: string }) => {
    words[text] = (words[text] ?? 0) + 1;
    return <div>{text}</div>;
  },
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const bot = (id: string, over: Partial<AgentInfo> = {}): AgentInfo =>
  ({ id, name: id, cli: "claude", status: "idle", preview: "hello", last_ts: 1_000, ...over }) as AgentInfo;

let root: Root | undefined;
let host: HTMLDivElement | undefined;
const draw = (node: ReactNode) => act(() => root!.render(node));

beforeEach(() => {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  for (const k of Object.keys(faces)) delete faces[k];
  for (const k of Object.keys(words)) delete words[k];
});

afterEach(() => {
  act(() => root?.unmount());
  document.body.innerHTML = "";
});

describe("a working bot's preview and time", () => {
  const writer = bot("writer", { status: "working" });
  const other = bot("other");
  const later = { ...writer, preview: "now reading files", last_ts: 2_000 };

  it("draws its own sidebar row again and no other", () => {
    // New closures each time, as App makes them.
    const sidebar = (agents: AgentInfo[], pick: (id: string) => void) => (
      <Sidebar
        agents={agents}
        groups={[]}
        ungrouped={[]}
        selected={null}
        selectedKind="agent"
        query=""
        renamingId={null}
        onQuery={() => {}}
        onSelectAgent={(id) => pick(id)}
        onCreateMenu={() => {}}
        onAgentCtx={() => {}}
        onGroupCtx={() => {}}
        onGroupMenu={() => {}}
        onGroupNewBot={() => {}}
        onToggleGroup={() => {}}
        onRenameGroup={() => {}}
        onStartRenameGroup={() => {}}
        onRenameAgent={() => {}}
        onRenameDone={() => {}}
        onMove={() => {}}
        onReorderGroup={() => {}}
        onOpenSettings={() => {}}
        onOpenTemplates={() => {}}
      />
    );
    const first = vi.fn();
    draw(sidebar([writer, other], first));
    const before = { ...faces };

    // The same list drawn again by its parent redraws no row.
    draw(sidebar([writer, other], first));
    expect(faces).toEqual(before);

    const second = vi.fn();
    draw(sidebar([later, other], second));
    expect(faces.writer).toBe(before.writer + 1);
    expect(faces.other).toBe(before.other);
    expect(host!.textContent).toContain("now reading files");

    // A row that did not redraw still calls the newest handler.
    const row = [...host!.querySelectorAll<HTMLElement>(".rail-row")].find((r) => r.textContent?.includes("other"))!;
    act(() => row.click());
    expect(second).toHaveBeenCalledWith("other");
    expect(first).not.toHaveBeenCalled();
  });

  it("leaves the balloons of its own chat as they are", () => {
    const messages: ChatMessage[] = [
      { id: "m1", role: "user", from: "user", ts: 1, text: "start" },
      { id: "m2", role: "assistant", from: "writer", ts: 2, text: "on it" },
    ];
    const thread = (agents: AgentInfo[], lines = messages) => (
      <ChatThread
        messages={lines}
        agents={agents}
        selected="writer"
        selectedKind="agent"
        currentAgent={agents[0]}
        stick
        onStick={() => {}}
        onSelectAgent={() => {}}
        onReply={() => {}}
        onAnswerChoice={() => {}}
        onApprove={() => {}}
      />
    );
    draw(thread([writer, other]));
    const before = words["on it"];
    expect(before).toBeGreaterThan(0);

    draw(thread([later, other]));
    expect(words["on it"]).toBe(before);

    // A new line draws itself, not the answer above it.
    draw(thread([later, other], [...messages, { id: "m3", role: "user", from: "user", ts: 3, text: "thanks" }]));
    expect(words.thanks).toBeGreaterThan(0);
    expect(words["on it"]).toBe(before);

    // A new name is drawn.
    draw(thread([{ ...later, name: "Writer two" }, other]));
    expect(words["on it"]).toBeGreaterThan(before);
  });
});
