import { describe, expect, it } from "vitest";
import { translate } from "./i18n";
import { isSubNote, runningIds, showsSubBadge, spanLabel, subCounts, subEntries, subPeer, subTimeLabel } from "./subView";
import type { AgentInfo, ChatMessage, SubAgent } from "./types";

const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) => translate("ko", key, vars);
const en = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) => translate("en", key, vars);
const sub = (over: Partial<SubAgent> = {}): SubAgent => ({ id: "t1", kind: "Explore", what: "", state: "done", since: 1000, until: 13_000, ...over });
const bot = (over: Partial<AgentInfo>) => ({ id: "a", name: "a", status: "working", ...over }) as AgentInfo;
const note = (over: Partial<ChatMessage>): ChatMessage =>
  ({ id: "m", role: "system", from: "to:sub:t1:Explore", kind: "sent", text: "go", ts: 1000, ...over }) as ChatMessage;

describe("a subagent's peer", () => {
  it("reads the call and the type off the note's sender, either way", () => {
    expect(subPeer("to:sub:toolu_1:Explore")).toEqual({ id: "toolu_1", kind: "Explore" });
    expect(subPeer("sub:call-1:[reviewer] pr #1297: 2")).toEqual({ id: "call-1", kind: "[reviewer] pr #1297: 2" });
    expect(subPeer("review")).toBeNull();
  });
  it("tells a note to a subagent from one with a teammate", () => {
    expect(isSubNote(note({}))).toBe(true);
    expect(isSubNote(note({ from: "sub:t1:Explore", kind: "received" }))).toBe(true);
    expect(isSubNote(note({ from: "to:review" }))).toBe(false);
    expect(isSubNote(note({ from: "sub:t1:Explore", kind: "tool" }))).toBe(false);
  });
});

describe("the badge's counts", () => {
  it("counts every subagent of the stretch, those running, and the background tasks", () => {
    const agent = bot({
      subagents: [sub(), sub({ id: "t2", state: "running" }), sub({ id: "t3", state: "failed" })],
      watch: [{ what: "CI", since: 0 }],
    });
    expect(subCounts(agent)).toEqual({ subs: 3, running: 1, background: 1 });
    expect([...runningIds(agent)]).toEqual(["t2"]);
  });
  it("shows the badge only while something runs", () => {
    expect(showsSubBadge(bot({}))).toBe(false);
    expect(showsSubBadge(bot({ subagents: [sub(), sub({ id: "t3", state: "failed" })] }))).toBe(false);
    expect(showsSubBadge(bot({ subagents: [sub({ state: "running" })] }))).toBe(true);
    expect(showsSubBadge(bot({ watch: [{ what: "CI", since: 0 }] }))).toBe(true);
  });
  it("leaves a teammate's bot out: its list is not ours to show", () => {
    expect(showsSubBadge(bot({ remote: "acme", subagents: [sub({ state: "running" })] }))).toBe(false);
  });
});

describe("the lines of a subagent run", () => {
  it("reads the record off the row that handed the work over, with the report", () => {
    const rows = [
      note({ sub: sub({ what: "Find it", state: "done", report: null }) }),
      note({ id: "r", from: "sub:t1:Explore", kind: "received", text: "It is here.", ts: 2000 }),
    ];
    const [entry] = subEntries(rows, new Set());
    expect(entry).toMatchObject({ id: "t1", kind: "Explore", what: "Find it", state: "done", report: "It is here." });
  });
  it("reads an older chat's two notes as done, and a lone prompt as stopped", () => {
    const [done] = subEntries(
      [note({}), note({ id: "r", from: "sub:t1:Explore", kind: "received", text: "ok", ts: 2000 })],
      new Set(),
    );
    expect(done.state).toBe("done");
    const [lone] = subEntries([note({})], new Set());
    expect(lone.state).toBe("stopped");
  });
  it("keeps one that is running only while the bot lists it as running", () => {
    const row = note({ sub: sub({ state: "running", until: null }) });
    expect(subEntries([row], new Set(["t1"]))[0].state).toBe("running");
    expect(subEntries([row], new Set())[0].state).toBe("stopped");
  });
  it("lists them in the order they started", () => {
    const rows = [note({ id: "a", from: "to:sub:b:X" }), note({ id: "b", from: "to:sub:a:Y" })];
    expect(subEntries(rows, new Set(["a", "b"])).map((e) => e.id)).toEqual(["b", "a"]);
  });
});

describe("the time on a line", () => {
  it("says seconds, minutes and hours", () => {
    expect(spanLabel(12_000, t)).toBe("12초");
    expect(spanLabel(3 * 60_000 + 20_000, t)).toBe("3분");
    expect(spanLabel(65 * 60_000, t)).toBe("1시간 5분");
    expect(spanLabel(12_000, en)).toBe("12s");
  });
  it("counts a running one up, and says how a failed or stopped one ended", () => {
    expect(subTimeLabel(sub({ state: "running", since: 0, until: null }), 2 * 60_000, t)).toBe("2분째");
    expect(subTimeLabel(sub({ state: "done" }), 0, t)).toBe("12초");
    expect(subTimeLabel(sub({ state: "failed", until: 42_000 }), 0, t)).toBe("실패 · 41초");
    expect(subTimeLabel(sub({ state: "stopped" }), 0, t)).toBe("멈춤 · 12초");
  });
});
