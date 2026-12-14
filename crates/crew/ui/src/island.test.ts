import { describe, expect, it } from "vitest";
import { LONG_RUN_MS } from "./botSignals";
import {
  botNotices,
  lifeAfterHover,
  ERROR_LIFE_MS,
  noticeLife,
  noticeStays,
  withoutAppPile,
  byRank,
  mostPressing,
  jumpTarget,
  pilePreview,
  pushNotice,
  type IslandNotice,
  type BotSnap,
} from "./island";
import type { AgentInfo } from "./types";

function bot(id: string, extra: Partial<AgentInfo> = {}): AgentInfo {
  return { id, name: id, status: "idle", ...extra } as AgentInfo;
}

function step(prev: Map<string, BotSnap>, agents: AgentInfo[], now: number) {
  return botNotices(prev, agents, now);
}

describe("botNotices", () => {
  it("says nothing about a bot it sees for the first time", () => {
    const { notices } = step(new Map(), [bot("a", { status: "blocked", asking: true })], 0);
    expect(notices).toEqual([]);
  });

  it("speaks up when a bot asks or waits on an approval", () => {
    const first = step(new Map(), [bot("a", { status: "working" }), bot("b", { status: "working" })], 0);
    const { notices } = step(
      first.snaps,
      [bot("a", { status: "working", asking: true }), bot("b", { status: "blocked" })],
      1000,
    );
    expect(notices).toEqual([
      { botId: "a", kind: "question" },
      { botId: "b", kind: "blocked" },
    ]);
  });

  it("keeps quiet about a finish the group lead speaks for, but not a question or a look", () => {
    const start = step(new Map(), [bot("a"), bot("b"), bot("c"), bot("d")], 0);
    const working = step(
      start.snaps,
      ["a", "b", "c", "d"].map((id) => bot(id, { status: "working" })),
      1000,
    );
    const later = 1000 + LONG_RUN_MS;
    const { notices } = step(
      working.snaps,
      [
        bot("a", { finish_quiet: true }),
        bot("b", { finish_quiet: true, failed: true }),
        bot("c", { status: "blocked", finish_quiet: true }),
        bot("d", { finish_quiet: true, asking: true }),
      ],
      later,
    );
    expect(notices).toEqual([
      { botId: "c", kind: "blocked" },
      { botId: "d", kind: "question" },
    ]);
  });

  it("does not repeat a question that is still open", () => {
    const first = step(new Map(), [bot("a")], 0);
    const asked = step(first.snaps, [bot("a", { asking: true })], 1);
    expect(asked.notices).toHaveLength(1);
    expect(step(asked.snaps, [bot("a", { asking: true })], 2).notices).toEqual([]);
  });

  it("marks a failed run and a long one, and lets a quick one pass", () => {
    const start = step(new Map(), [bot("a"), bot("b"), bot("c")], 0);
    const working = step(
      start.snaps,
      [bot("a", { status: "working" }), bot("b", { status: "working" }), bot("c", { status: "working" })],
      1000,
    );
    const quick = step(
      working.snaps,
      [bot("a", { status: "idle", failed: true }), bot("b"), bot("c", { status: "working" })],
      2000,
    );
    expect(quick.notices).toEqual([{ botId: "a", kind: "failure" }]);
    const long = step(quick.snaps, [bot("a"), bot("b"), bot("c")], 1000 + LONG_RUN_MS);
    expect(long.notices).toEqual([{ botId: "c", kind: "success" }]);
  });

  it("keeps quiet when a long run answered a bot waiting on it", () => {
    const start = step(new Map(), [bot("a"), bot("b")], 0);
    const working = step(
      start.snaps,
      [bot("a", { status: "working", for_bot: true }), bot("b", { status: "working", for_bot: true })],
      1000,
    );
    const done = step(
      working.snaps,
      [bot("a", { for_bot: true }), bot("b", { failed: true, for_bot: true })],
      1000 + LONG_RUN_MS,
    );
    expect(done.notices).toEqual([{ botId: "b", kind: "failure" }]);
  });

  it("waits for a teammate's answer before it says a run is done", () => {
    const start = step(new Map(), [bot("lead"), bot("gone")], 0);
    const working = step(start.snaps, [bot("lead", { status: "working" }), bot("gone", { status: "working" })], 1000);
    const told = step(
      working.snaps,
      [bot("lead", { awaiting: true }), bot("gone", { awaiting: true })],
      1000 + LONG_RUN_MS,
    );
    expect(told.notices).toEqual([]);
    // lead: the answer's turn runs and ends. gone: the wait ends with no turn.
    const answered = step(
      told.snaps,
      [bot("lead", { status: "working" }), bot("gone")],
      2000 + LONG_RUN_MS,
    );
    expect(answered.notices).toEqual([{ botId: "gone", kind: "success" }]);
    const done = step(answered.snaps, [bot("lead"), bot("gone")], 3000 + LONG_RUN_MS);
    expect(done.notices).toEqual([{ botId: "lead", kind: "success" }]);
  });

  it("says the answer to the user's own question while teammates still work", () => {
    const start = step(new Map(), [bot("lead")], 0);
    const working = step(start.snaps, [bot("lead", { status: "working" })], 1000);
    const told = step(working.snaps, [bot("lead", { awaiting: true })], 1000 + LONG_RUN_MS);
    const asked = step(told.snaps, [bot("lead", { status: "working", awaiting: true, answered: true })], 2000 + LONG_RUN_MS);
    const answer = step(asked.snaps, [bot("lead", { awaiting: true, answered: true })], 2000 + 2 * LONG_RUN_MS);
    expect(answer.notices).toEqual([{ botId: "lead", kind: "success" }]);
    // The work handed out is still said, once, when it is over.
    const over = step(answer.snaps, [bot("lead")], 3000 + 2 * LONG_RUN_MS);
    expect(over.notices).toEqual([{ botId: "lead", kind: "success" }]);
  });

  it("waits for background work before it says a run is done, and says it once", () => {
    const watch = [{ what: "Watch deploy run" }] as AgentInfo["watch"];
    const start = step(new Map(), [bot("a"), bot("b")], 0);
    const working = step(start.snaps, [bot("a", { status: "working" }), bot("b", { status: "working" })], 1000);
    // Both end long runs with a deploy still watched: not done yet.
    const left = step(working.snaps, [bot("a", { watch }), bot("b", { watch })], 1000 + LONG_RUN_MS);
    expect(left.notices).toEqual([]);
    const still = step(left.snaps, [bot("a", { watch }), bot("b", { watch })], 2000 + LONG_RUN_MS);
    expect(still.notices).toEqual([]);
    // a: a quick result turn; done counts from the first run's start.
    const result = step(still.snaps, [bot("a", { status: "working" }), bot("b", { watch })], 3000 + LONG_RUN_MS);
    expect(result.notices).toEqual([]);
    // b: the watch just ends, no turn.
    const over = step(result.snaps, [bot("a"), bot("b")], 3500 + LONG_RUN_MS);
    expect(over.notices).toEqual([
      { botId: "a", kind: "success" },
      { botId: "b", kind: "success" },
    ]);
    const after = step(over.snaps, [bot("a"), bot("b")], 9000 + LONG_RUN_MS);
    expect(after.notices).toEqual([]);
  });

  it("keeps a held finish quiet for the group lead, and says a failed result", () => {
    const watch = [{ what: "Watch CI" }] as AgentInfo["watch"];
    const start = step(new Map(), [bot("a"), bot("b")], 0);
    const working = step(start.snaps, [bot("a", { status: "working" }), bot("b", { status: "working" })], 1000);
    const left = step(working.snaps, [bot("a", { watch, finish_quiet: true }), bot("b", { watch })], 1000 + LONG_RUN_MS);
    const result = step(left.snaps, [bot("a", { finish_quiet: true }), bot("b", { failed: true })], 2000 + LONG_RUN_MS);
    expect(result.notices).toEqual([{ botId: "b", kind: "failure" }]);
  });

  it("keeps the start of a run across lists", () => {
    const a = step(new Map(), [bot("a")], 0);
    const b = step(a.snaps, [bot("a", { status: "working" })], 10);
    const c = step(b.snaps, [bot("a", { status: "working" })], 20);
    expect(c.snaps.get("a")?.startedAt).toBe(10);
  });

  it("asks before it reports how a run ended", () => {
    const a = step(new Map(), [bot("a", { status: "working" })], 0);
    const b = step(a.snaps, [bot("a", { asking: true, failed: true })], 1);
    expect(b.notices).toEqual([{ botId: "a", kind: "question" }]);
  });
});

describe("byRank", () => {
  it("puts what waits on the user last, so it lands on top", () => {
    expect(
      byRank([
        { botId: "a", kind: "blocked" as const },
        { botId: "b", kind: "success" as const },
        { botId: "c", kind: "failure" as const },
      ]).map((n) => n.botId),
    ).toEqual(["b", "c", "a"]);
  });
});

describe("mostPressing", () => {
  it("picks what waits on the user, however old", () => {
    const n = (kind: IslandNotice["kind"]): IslandNotice => ({ seq: 1, stays: true, piled: true, kind, text: "" }) as IslandNotice;
    expect(mostPressing([n("ok"), n("success"), n("question"), n("warn")])).toBe("question");
    expect(mostPressing([n("ok"), n("warn")])).toBe("warn");
  });
});

describe("pushNotice", () => {
  const plain = (seq: number, text: string): IslandNotice => ({ seq, stays: false, piled: false, kind: "ok", text });
  const about = (seq: number, botId: string): IslandNotice => ({
    seq,
    stays: false,
    piled: false,
    kind: "success",
    botId,
  });
  const seqs = (ns: IslandNotice[]) => ns.map((n) => n.seq);

  it("stacks the newest on top", () => {
    const { stack, dropped } = pushNotice([plain(1, "a")], about(2, "x"));
    expect(seqs(stack)).toEqual([2, 1]);
    expect(dropped).toEqual([]);
  });

  it("lets a newer word about the same bot, or the same words, take the old one's place", () => {
    const start = [about(2, "x"), plain(1, "a")];
    let r = pushNotice(start, about(3, "x"));
    expect(seqs(r.stack)).toEqual([3, 1]);
    expect(seqs(r.dropped)).toEqual([2]);
    r = pushNotice(start, plain(4, "a"));
    expect(seqs(r.stack)).toEqual([4, 2]);
    expect(seqs(r.dropped)).toEqual([1]);
  });

  it("lets the same words of another kind stand on their own", () => {
    const err: IslandNotice = { seq: 1, stays: true, piled: false, kind: "error", text: "a" };
    expect(seqs(pushNotice([err], plain(2, "a")).stack)).toEqual([2, 1]);
  });

  it("past the limit, drops passing news before what waits on the user", () => {
    const asked: IslandNotice = { seq: 1, stays: true, piled: true, kind: "question", botId: "q" };
    const { stack, dropped } = pushNotice([plain(2, "b"), asked], plain(3, "c"), 2);
    expect(seqs(stack)).toEqual([3, 1]);
    expect(seqs(dropped)).toEqual([2]);
  });

  it("pushes the oldest out past the limit", () => {
    const { stack, dropped } = pushNotice([plain(2, "b"), plain(1, "a")], plain(3, "c"), 2);
    expect(seqs(stack)).toEqual([3, 2]);
    expect(seqs(dropped)).toEqual([1]);
  });
});

describe("notice timing", () => {
  it("keeps a bot notice that waits, and lets app phrases go", () => {
    expect(noticeStays("question")).toBe(true);
    expect(noticeStays("blocked")).toBe(true);
    expect(noticeStays("failure")).toBe(true);
    expect(noticeStays("success")).toBe(false);
    expect(noticeStays("error")).toBe(false);
    expect(noticeStays("warn")).toBe(false);
    expect(noticeStays("ok")).toBe(false);
  });

  it("gives a brief confirmation 3 seconds, an error 7, and the rest 5", () => {
    expect(noticeLife("ok", "auto", true)).toBe(3000);
    expect(noticeLife("ok", "auto")).toBe(5000);
    expect(noticeLife("warn", "auto")).toBe(5000);
    expect(noticeLife("success", "auto")).toBe(5000);
    expect(noticeLife("error", "auto")).toBe(ERROR_LIFE_MS);
    expect(ERROR_LIFE_MS).toBe(7000);
  });

  it("holds bot notices when Settings say so, and never an app phrase", () => {
    expect(noticeLife("question", "auto")).toBeNull();
    expect(noticeLife("blocked", "auto")).toBeNull();
    expect(noticeLife("failure", "auto")).toBeNull();
    expect(noticeLife("failure", "keep")).toBeNull();
    expect(noticeLife("success", "keep")).toBeNull();
    expect(noticeLife("error", "keep")).toBe(ERROR_LIFE_MS);
    expect(noticeLife("ok", "keep")).toBe(5000);
    expect(noticeLife("warn", "keep")).toBe(5000);
    expect(noticeLife("ok", "keep", true)).toBe(3000);
    expect(noticeLife("error", "keep", true)).toBe(3000);
  });

  it("drops an app phrase already in the pile, and leaves a bot notice", () => {
    const err: IslandNotice = { seq: 1, stays: true, piled: true, kind: "error", text: "이름을 입력하세요" };
    const ok: IslandNotice = { seq: 2, stays: true, piled: true, kind: "ok", text: "저장됨" };
    const live: IslandNotice = { seq: 3, stays: false, piled: false, kind: "warn", text: "잠깐" };
    const asked: IslandNotice = { seq: 4, stays: true, piled: true, kind: "question", botId: "q" };
    expect(withoutAppPile([err, ok, live, asked])).toEqual([live, asked]);
  });

  it("goes on where it stopped once the pointer leaves, with a beat to spare", () => {
    expect(lifeAfterHover(3000)).toBe(3000);
    expect(lifeAfterHover(200)).toBe(1200);
    expect(lifeAfterHover(0)).toBe(1200);
  });
});

describe("pilePreview", () => {
  const about = (seq: number, botId: string, kind: IslandNotice["kind"]): IslandNotice =>
    ({ seq, stays: true, piled: true, kind, botId }) as IslandNotice;

  it("shows what most needs the user, the newest of equals", () => {
    // Newest first, as the stack holds them.
    const pile = [
      about(9, "dev", "success"),
      about(8, "arch", "question"),
      about(7, "dbg", "blocked"),
      about(6, "lead", "question"),
      about(5, "des", "success"),
    ];
    expect(pilePreview(pile)).toEqual({ lead: pile[1], others: 4 });
  });

  it("counts no others for a pile of one", () => {
    const one = [about(3, "dev", "success")];
    expect(pilePreview(one)).toEqual({ lead: one[0], others: 0 });
  });

  it("passes over what cannot be drawn, and gives up when nothing can", () => {
    const pile = [about(2, "gone", "question"), about(1, "dev", "success")];
    const drawable = (n: IslandNotice) => !("botId" in n) || n.botId !== "gone";
    expect(pilePreview(pile, drawable)).toEqual({ lead: pile[1], others: 1 });
    expect(pilePreview([pile[0]], drawable)).toBeNull();
  });

  it("brings up the next most pressing once the shown one is closed", () => {
    const pile = [about(3, "a", "success"), about(2, "b", "question"), about(1, "c", "blocked")];
    const left = pile.filter((n) => n.seq !== 2);
    expect(pilePreview(left)?.lead.seq).toBe(1);
  });
});

describe("jumpTarget", () => {
  const about = (seq: number, botId: string, kind: IslandNotice["kind"], piled = true): IslandNotice =>
    ({ seq, stays: true, piled, kind, botId }) as IslandNotice;
  const live = new Set(["arch", "dbg", "dev", "des"]);

  it("takes what most needs the user, the newest of equals, rows and pile alike", () => {
    // Newest first. A fresh success row does not outrank an older question in the pile.
    const stack = [
      about(9, "dev", "success", false),
      about(8, "arch", "question"),
      about(7, "dbg", "blocked"),
      about(6, "des", "question"),
    ];
    expect(jumpTarget(stack, live)).toBe(stack[1]);
  });

  it("walks down the list as each bot's notices close", () => {
    let stack = [about(4, "dev", "success"), about(3, "arch", "failure"), about(2, "dbg", "blocked")];
    const order: string[] = [];
    for (let hit = jumpTarget(stack, live); hit; hit = jumpTarget(stack, live)) {
      order.push(hit.botId);
      // Opening a bot closes its notices.
      stack = stack.filter((n) => !("botId" in n && n.botId === hit.botId));
    }
    expect(order).toEqual(["dbg", "arch", "dev"]);
  });

  it("leaves out app phrases and bots gone from the list, and gives up when nothing is left", () => {
    const phrase: IslandNotice = { seq: 5, stays: false, piled: false, kind: "error", text: "복사 실패" };
    const stack = [phrase, about(2, "gone", "question"), about(1, "dev", "success")];
    expect(jumpTarget(stack, live)).toBe(stack[2]);
    expect(jumpTarget([phrase, stack[1]], live)).toBeNull();
    expect(jumpTarget([], live)).toBeNull();
  });
});
