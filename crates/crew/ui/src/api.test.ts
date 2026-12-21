import { beforeEach, describe, expect, it, vi } from "vitest";
import { api, fileStateMap, linkStateMap, newestOnly, oneAtATime } from "./api";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));

const face = {
  id: "bot-3",
  model: null,
  effort: null,
  unsetModel: false,
  unsetEffort: false,
  title: null,
  role: null,
  description: null,
  unsetTitle: false,
  unsetRole: false,
  unsetDescription: false,
  shape: "cloud",
  color: "#f60",
  cwd: null,
  unsetCwd: false,
};

describe("api.setAgent", () => {
  beforeEach(() => {
    mocks.invoke.mockReset();
  });

  it("passes the whole payload to set_agent", async () => {
    await api.setAgent(face);
    // Whole payload, not a spot check: `set_agent` rejects a missing key, and
    // a wrapper that hand-picked which ones to forward is what broke it.
    expect(mocks.invoke.mock.calls[0]).toEqual(["set_agent", face]);
  });

  it("carries a caller's unsetCwd rather than a default", async () => {
    await api.setAgent({ ...face, cwd: null, unsetCwd: true });
    const [cmd, args] = mocks.invoke.mock.calls[0];
    expect(cmd).toBe("set_agent");
    expect(args).toMatchObject({ unsetCwd: true });
  });
});

describe("api.setCwd", () => {
  beforeEach(() => {
    mocks.invoke.mockReset();
  });

  it("sets only the working folder", async () => {
    await api.setCwd("bot-3", "/tmp/app");
    expect(mocks.invoke.mock.calls[0]).toEqual([
      "set_agent",
      {
        id: "bot-3",
        model: null,
        effort: null,
        unsetModel: false,
        unsetEffort: false,
        title: null,
        description: null,
        role: null,
        unsetTitle: false,
        unsetDescription: false,
        unsetRole: false,
        cwd: "/tmp/app",
        unsetCwd: false,
      },
    ]);
  });
});

describe("api.listModels", () => {
  beforeEach(() => {
    mocks.invoke.mockReset();
  });

  it("keeps an installed CLI's list but asks again for a missing one", async () => {
    mocks.invoke.mockResolvedValue({ models: ["sonnet"], installed: true });
    await api.listModels("claude");
    await api.listModels("claude");
    expect(mocks.invoke).toHaveBeenCalledTimes(1);

    mocks.invoke.mockReset();
    mocks.invoke.mockResolvedValue({ models: [], installed: false });
    await api.listModels("grok");
    await api.listModels("grok");
    expect(mocks.invoke).toHaveBeenCalledTimes(2);
  });
});

describe("remote router commands", () => {
  beforeEach(() => {
    mocks.invoke.mockReset();
  });

  // The Rust side reads these keys by name. A renamed one is a missing
  // argument there, so the whole shape is pinned.
  it("sends remote_join every key, nulls included", async () => {
    const args = {
      url: "wss://router.example.com:7420",
      alias: "team",
      name: "ada",
      invite: null,
      cli: "claude",
      avatar: null,
      avatarShape: "cloud",
      avatarColor: "#4f8cff",
      role: null,
    };
    await api.remoteJoin(args);
    expect(mocks.invoke.mock.calls[0]).toEqual(["remote_join", args]);
  });

  it("sends remote_set with the lists it leaves alone as null", async () => {
    await api.remoteSet({ alias: "team", trusted: ["acc_k3j9"], blocked: null });
    expect(mocks.invoke.mock.calls[0]).toEqual([
      "remote_set",
      { alias: "team", trusted: ["acc_k3j9"], blocked: null },
    ]);
  });

  it("names the router by alias everywhere else", async () => {
    await api.remoteProbe("ws://10.0.0.2:7420");
    await api.remoteList();
    await api.remoteLeave("team");
    await api.getTeamMemory("team");
    await api.setTeamMemory("team", "notes", 3);
    expect(mocks.invoke.mock.calls).toEqual([
      ["remote_probe", { url: "ws://10.0.0.2:7420" }],
      ["remote_list"],
      ["remote_leave", { alias: "team" }],
      ["team_memory_get", { alias: "team" }],
      ["team_memory_set", { alias: "team", text: "notes", version: 3 }],
    ]);
  });
});

describe("newestOnly", () => {
  it("drops an answer that lands after a later call's", async () => {
    const pending: Array<(v: string) => void> = [];
    const fetch = newestOnly(
      () => new Promise<string>((resolve) => pending.push(resolve)),
    );
    const older = fetch();
    const newer = fetch();
    pending[1]("new");
    expect(await newer).toBe("new");
    pending[0]("old");
    expect(await older).toBeNull();
  });

  it("keeps an older answer that lands first", async () => {
    const pending: Array<(v: string) => void> = [];
    const fetch = newestOnly(
      () => new Promise<string>((resolve) => pending.push(resolve)),
    );
    const older = fetch();
    const newer = fetch();
    pending[0]("old");
    expect(await older).toBe("old");
    pending[1]("new");
    expect(await newer).toBe("new");
  });
});

describe("oneAtATime", () => {
  it("skips a turn while the last one is still out", async () => {
    const poll = oneAtATime();
    let release = () => {};
    const work = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          release = resolve;
        }),
    );
    const first = poll(work);
    await poll(work);
    expect(work).toHaveBeenCalledTimes(1);
    release();
    await first;
    void poll(work);
    expect(work).toHaveBeenCalledTimes(2);
  });

  it("frees the next turn after one that failed", async () => {
    const poll = oneAtATime();
    await expect(poll(() => Promise.reject(new Error("down")))).rejects.toThrow(
      "down",
    );
    const work = vi.fn(() => Promise.resolve());
    await poll(work);
    expect(work).toHaveBeenCalledTimes(1);
  });
});

describe("archive commands", () => {
  it("keeps the links gh could read, by address", () => {
    expect(
      linkStateMap([
        { url: "https://github.com/a/b/pull/1", kind: "pr", state: "merged", title: "Fix" },
        { url: "https://github.com/a/b/issues/2" },
        { url: "https://github.com/a/b/issues/3", kind: "pr", state: "open", title: "Moved" },
      ]),
    ).toEqual({
      "https://github.com/a/b/pull/1": { state: "merged", title: "Fix", kind: "pr" },
      "https://github.com/a/b/issues/3": { state: "open", title: "Moved", kind: "pr" },
    });
  });

  it("reads file_states in the order it was asked, and drops what it does not know", () => {
    expect(fileStateMap(["/a", "/b", "/c"], ["exists", "missing", "blocked"])).toEqual({
      "/a": "exists",
      "/b": "missing",
      "/c": "blocked",
    });
    expect(fileStateMap(["/a", "/b"], ["exists"])).toEqual({ "/a": "exists" });
    // An old daemon answered true and false: no state, so no strike-through.
    expect(fileStateMap(["/a", "/b"], [true, false])).toEqual({});
  });

  it("puts a group away, restores it and deletes it by the daemon's commands", async () => {
    mocks.invoke.mockResolvedValue({});
    await api.archiveGroup("g1", true, 3);
    await api.archiveGroup("g2", false, null);
    await api.listArchivedGroups();
    await api.restoreGroup("g1");
    await api.deleteArchivedGroup("g1");
    expect(mocks.invoke.mock.calls.slice(-5)).toEqual([
      ["archive_group", { id: "g1", stop: true, slot: 3 }],
      ["archive_group", { id: "g2", stop: false, slot: null }],
      ["list_archived_groups"],
      ["restore_group", { id: "g1" }],
      ["delete_archived_group", { id: "g1" }],
    ]);
  });

  it("calls the daemon's commands by their names", async () => {
    mocks.invoke.mockResolvedValueOnce([]).mockResolvedValueOnce(["exists"]);
    await api.archivePins("bot-a");
    await api.fileStates(["/a"]);
    expect(mocks.invoke.mock.calls.slice(-2)).toEqual([
      ["get_pins", { agent: "bot-a" }],
      ["file_states", { paths: ["/a"] }],
    ]);
  });

  it("pages the archive and drops gone rows by the daemon's names", async () => {
    mocks.invoke.mockResolvedValueOnce({ items: [] }).mockResolvedValueOnce(["/a", "/b"]);
    const ask = { agent: "bot-a", team: true, tab: "files" as const, query: "", after: null, limit: 60 };
    await api.archiveItems(ask);
    await expect(api.dropArchive("bot-a", ["/b"])).resolves.toEqual(["/a", "/b"]);
    expect(mocks.invoke.mock.calls.slice(-2)).toEqual([
      ["archive_items", ask],
      ["drop_archive_items", { agent: "bot-a", keys: ["/b"] }],
    ]);
  });

  it("leaves and takes back feedback by the daemon's names", async () => {
    mocks.invoke.mockResolvedValue({ marks: [] });
    await api.feedbackGet("bot-a");
    await api.feedbackRate("bot-a", "m1", false, "틀렸어요", "The fix is…");
    await api.feedbackRate("bot-a", "m1", null, "", "");
    expect(mocks.invoke.mock.calls.slice(-3)).toEqual([
      ["feedback_get", { agent: "bot-a" }],
      ["feedback_rate", { agent: "bot-a", id: "m1", up: false, reason: "틀렸어요", quote: "The fix is…" }],
      ["feedback_rate", { agent: "bot-a", id: "m1", up: null, reason: "", quote: "" }],
    ]);
  });

  it("edits lessons by the daemon's names", async () => {
    mocks.invoke.mockResolvedValue({ marks: [] });
    await api.feedbackLessonPut("bot-a", null, "결론 먼저", false);
    await api.feedbackLessonPut("bot-a", "l1", "결론 먼저, 3줄 안에", false);
    await api.feedbackLessonPin("bot-a", "l1", true);
    await api.feedbackLessonRemove("bot-a", "l1");
    await api.feedbackLessonRestore("bot-a", "l2");
    await api.feedbackReads("bot-a");
    expect(mocks.invoke.mock.calls.slice(-6)).toEqual([
      ["feedback_lesson_put", { agent: "bot-a", id: null, text: "결론 먼저", keep: false }],
      ["feedback_lesson_put", { agent: "bot-a", id: "l1", text: "결론 먼저, 3줄 안에", keep: false }],
      ["feedback_lesson_pin", { agent: "bot-a", id: "l1", pinned: true }],
      ["feedback_lesson_remove", { agent: "bot-a", id: "l1" }],
      ["feedback_lesson_restore", { agent: "bot-a", id: "l2" }],
      ["feedback_reads", { agent: "bot-a" }],
    ]);
  });
});

describe("api group lead calls", () => {
  beforeEach(() => {
    mocks.invoke.mockReset();
    mocks.invoke.mockResolvedValue({ id: "g1", name: "앱 출시", collapsed: false, items: [] });
  });

  it("makes a group with its new lead, worktree choice and notes in one create_group", async () => {
    const lead = { id: "lead-1", name: "앱 출시 대표", cli: "claude", model: "opus", effort: "high", cmd: null, shape: "circle", color: "#f2a65a" };
    await api.createGroup({ name: "앱 출시", folder: "/w", newLead: lead, worktree: false, memory: "규칙" });
    expect(mocks.invoke.mock.calls[0]).toEqual([
      "create_group",
      { name: "앱 출시", folder: "/w", bots: null, lead: null, newLead: lead, worktree: false, memory: "규칙" },
    ]);
  });

  it("hands a lead on, makes a new one, or clears it with set_group_lead", async () => {
    await api.setGroupLead("g1", "sun");
    await api.setGroupLead("g1", null, { name: "새 대표", cli: "codex" });
    await api.setGroupLead("g1", null);
    expect(mocks.invoke.mock.calls).toEqual([
      ["set_group_lead", { group: "g1", lead: "sun", newLead: null }],
      ["set_group_lead", { group: "g1", lead: null, newLead: { name: "새 대표", cli: "codex" } }],
      ["set_group_lead", { group: "g1", lead: null, newLead: null }],
    ]);
  });
});
