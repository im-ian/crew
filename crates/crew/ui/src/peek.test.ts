import { describe, expect, it } from "vitest";
import { translate, type TFn } from "./i18n";
import type { AgentInfo, ChatMessage, Role } from "./types";
import { displayWho, noteRef, peekMessages, peekPeerId, sentTarget } from "./peek";

const AGENTS = new Set(["alpha", "beta", "gamma"]);

function msg(
  role: Role,
  from: string,
  text: string,
  extra: Partial<ChatMessage> = {},
): ChatMessage {
  return {
    id: extra.id || from + "-" + text.slice(0, 8),
    role,
    from,
    text,
    ts: extra.ts ?? 1,
    ...extra,
  };
}

describe("sentTarget", () => {
  it("reads the bot id off a to: from", () => {
    expect(sentTarget("to:beta")).toBe("beta");
    expect(sentTarget("beta")).toBe(null);
  });
});

describe("displayWho", () => {
  const t: TFn = (key, vars) => translate("en", key, vars);

  it("names a bot on the roster, and only calls a missing one deleted", () => {
    const beta = { id: "beta", name: "Beta" } as AgentInfo;
    expect(displayWho("beta", beta, t)).toBe("Beta");
    expect(displayWho("beta", { ...beta, name: "" }, t)).toBe("beta");
    expect(displayWho("bot-mvj2zo29", null, t)).toBe("Deleted bot");
    expect(displayWho("#room", null, t)).toBe("#room");
  });

  it("names a subagent by its type", () => {
    expect(displayWho("sub:toolu_1:Explore", null, t)).toBe("Explore subagent");
    expect(displayWho("sub:toolu_2:codex:rescue", null, t)).toBe(
      "codex:rescue subagent",
    );
    expect(displayWho("sub:call-1:[reviewer] pr #1297", null, t)).toBe(
      "[reviewer] pr #1297 subagent",
    );
  });
});

describe("peekPeerId", () => {
  it("names the other bot on sent, received, and handoff rows", () => {
    expect(
      peekPeerId(msg("system", "to:beta", "hi", { kind: "sent" }), AGENTS),
    ).toBe("beta");
    expect(
      peekPeerId(msg("system", "beta", "hi", { kind: "received" }), AGENTS),
    ).toBe("beta");
    expect(
      peekPeerId(msg("system", "beta", "done", { kind: "handoff" }), AGENTS),
    ).toBe("beta");
  });

  it("reads a progress report as a handoff marked in progress", () => {
    const row = msg("system", "beta", "CI를 보는 중", { kind: "progress" });
    expect(peekPeerId(row, AGENTS)).toBe("beta");
    expect(noteRef(row, [])).toEqual({ kind: "handoff", progress: true, otherId: "beta" });
    // The result is the plain handoff.
    expect(noteRef(msg("system", "beta", "끝", { kind: "handoff" }), [])).toEqual({
      kind: "handoff",
      otherId: "beta",
    });
  });

  it("infers sent/received when kind was not stored", () => {
    expect(peekPeerId(msg("system", "to:beta", "hi"), AGENTS)).toBe("beta");
    expect(peekPeerId(msg("system", "beta", "hi"), AGENTS)).toBe("beta");
  });

  it("skips channels, routines, and ordinary chat", () => {
    expect(
      peekPeerId(msg("system", "#room", "hi", { kind: "received" }), AGENTS),
    ).toBe(null);
    expect(peekPeerId(msg("system", "morning", "standup"), AGENTS)).toBe(null);
    expect(peekPeerId(msg("user", "user", "hello"), AGENTS)).toBe(null);
    expect(peekPeerId(msg("assistant", "alpha", "ok"), AGENTS)).toBe(null);
    expect(peekPeerId(msg("system", "to:nobody", "hi"), AGENTS)).toBe(null);
  });
});

describe("peekMessages", () => {
  it("reads a subagent's prompt and report as a side chat", () => {
    const rows = peekMessages(
      [
        msg("system", "to:sub:toolu_1:Explore", "where is the parser?", {
          kind: "sent",
        }),
        msg("system", "sub:toolu_1:Explore", "in headless.rs", {
          kind: "received",
        }),
        msg("system", "to:sub:toolu_2:Explore", "and the tests?", {
          kind: "sent",
        }),
        msg("assistant", "alpha", "Found it."),
      ],
      "sub:toolu_1:Explore",
      "alpha",
      AGENTS,
    );
    expect(rows.map((m) => [m.from, m.text])).toEqual([
      ["alpha", "where is the parser?"],
      ["sub:toolu_1:Explore", "in headless.rs"],
    ]);
  });

  it("reads a side chat with a bot that was deleted", () => {
    const rows = peekMessages(
      [
        msg("system", "bot-gone", "rock", { kind: "received" }),
        msg("assistant", "beta", "paper", { peer: "bot-gone" }),
      ],
      "bot-gone",
      "beta",
      AGENTS,
    );
    expect(rows.map((m) => [m.from, m.text])).toEqual([
      ["bot-gone", "rock"],
      ["beta", "paper"],
    ]);
  });

  it("rebuilds the initiator's sent + handoff as both speakers", () => {
    const rows = peekMessages(
      [
        msg("user", "user", "ask beta"),
        msg("assistant", "alpha", "I'll ask"),
        msg("system", "to:beta", "please review", { kind: "sent" }),
        msg("system", "beta", "looks good", { kind: "handoff" }),
        msg("assistant", "alpha", "Beta said looks good"),
      ],
      "beta",
      "alpha",
      AGENTS,
    );
    expect(rows.map((m) => [m.from, m.text])).toEqual([
      ["alpha", "please review"],
      ["beta", "looks good"],
    ]);
  });

  it("includes the callee's reply to the turn the peer asked for", () => {
    const rows = peekMessages(
      [
        msg("system", "alpha", "please review", {
          kind: "received",
          peer: "alpha",
        }),
        msg("system", "read_file", "path=foo", { kind: "tool", peer: "alpha" }),
        msg("assistant", "beta", "looks good", { peer: "alpha" }),
      ],
      "alpha",
      "beta",
      AGENTS,
    );
    expect(rows.map((m) => [m.from, m.text])).toEqual([
      ["alpha", "please review"],
      ["beta", "looks good"],
    ]);
  });

  // The bot told the user who won, in its own chat. Shown beside the thread
  // too, it was the same answer twice.
  it("leaves out what the bot says to the user, even right after a note", () => {
    const rows = peekMessages(
      [
        msg("system", "alpha", "rock", { kind: "received" }),
        msg("assistant", "beta", "alpha won"),
        msg("user", "user", "again"),
        msg("assistant", "beta", "ok"),
      ],
      "alpha",
      "beta",
      AGENTS,
    );
    expect(rows.map((m) => [m.from, m.text])).toEqual([["alpha", "rock"]]);
  });

  it("keeps an answer that repeats the tell", () => {
    const rows = peekMessages(
      [
        msg("system", "alpha", "보", { kind: "received", peer: "alpha" }),
        msg("assistant", "beta", "보", { peer: "alpha" }),
      ],
      "alpha",
      "beta",
      AGENTS,
    );
    expect(rows.map((m) => [m.from, m.text])).toEqual([
      ["alpha", "보"],
      ["beta", "보"],
    ]);
  });

  // The bot answered and ran `crew tell` back. The peer got the tell alone,
  // and showing the reply too was the same throw twice.
  it("lets a tell back stand for the turn's reply", () => {
    const rows = peekMessages(
      [
        msg("system", "alpha", "가위", { kind: "received", peer: "alpha" }),
        msg("system", "run_terminal_command", "crew tell alpha", {
          kind: "tool",
          peer: "alpha",
        }),
        msg("assistant", "beta", "**바위.** 내가 이겼다.", { peer: "alpha" }),
        msg("system", "to:alpha", "바위. 내가 이겼다.", {
          kind: "sent",
          peer: "alpha",
        }),
        msg("system", "alpha", "또 해", { kind: "received", peer: "alpha" }),
        msg("assistant", "beta", "보", { peer: "alpha" }),
      ],
      "alpha",
      "beta",
      AGENTS,
    );
    expect(rows.map((m) => [m.from, m.text])).toEqual([
      ["alpha", "가위"],
      ["beta", "바위. 내가 이겼다."],
      ["alpha", "또 해"],
      ["beta", "보"],
    ]);
  });

  it("keeps the reply when the tell back says nothing", () => {
    const rows = peekMessages(
      [
        msg("system", "alpha", "가위", { kind: "received", peer: "alpha" }),
        msg("assistant", "beta", "바위", { peer: "alpha" }),
        msg("system", "to:alpha", "[crew from:beta]", {
          kind: "sent",
          peer: "alpha",
        }),
      ],
      "alpha",
      "beta",
      AGENTS,
    );
    expect(rows.map((m) => [m.from, m.text])).toEqual([
      ["alpha", "가위"],
      ["beta", "바위"],
    ]);
  });

  it("keeps a reply to another peer out", () => {
    const rows = peekMessages(
      [msg("assistant", "beta", "for gamma", { peer: "gamma" })],
      "alpha",
      "beta",
      AGENTS,
    );
    expect(rows).toEqual([]);
  });

  it("leaves the user's words in the chat where they were typed", () => {
    const rows = peekMessages(
      [
        msg("system", "user", "@beta say hi", { peer: "alpha" }),
        msg("assistant", "beta", "hi", { peer: "alpha" }),
      ],
      "alpha",
      "beta",
      AGENTS,
    );
    expect(rows.map((m) => [m.from, m.text])).toEqual([["beta", "hi"]]);
  });

  it("leaves a forwarded copy of the user's words out of the side chat", () => {
    const rows = peekMessages(
      [
        msg("user", "user", "@beta say hi"),
        msg("system", "to:beta", "@beta say hi", { kind: "sent", mention: true }),
        msg("system", "to:beta", "please review", { kind: "sent" }),
        msg("system", "beta", "hi", { kind: "handoff" }),
      ],
      "beta",
      "alpha",
      AGENTS,
    );
    expect(rows.map((m) => [m.from, m.text])).toEqual([
      ["alpha", "please review"],
      ["beta", "hi"],
    ]);
  });

  it("keeps a bot's tell that repeats the user's words", () => {
    const rows = peekMessages(
      [
        msg("user", "user", "README 고쳐줘"),
        msg("system", "to:beta", "README 고쳐줘", { kind: "sent" }),
        msg("system", "beta", "고쳤어", { kind: "handoff" }),
      ],
      "beta",
      "alpha",
      AGENTS,
    );
    expect(rows.map((m) => [m.from, m.text])).toEqual([
      ["alpha", "README 고쳐줘"],
      ["beta", "고쳤어"],
    ]);
  });

  it("keeps each peer's thread separate", () => {
    const rows = peekMessages(
      [
        msg("system", "to:beta", "review this", { kind: "sent" }),
        msg("system", "to:gamma", "ship it", { kind: "sent" }),
        msg("system", "beta", "nits only", { kind: "handoff" }),
        msg("system", "gamma", "shipped", { kind: "handoff" }),
      ],
      "beta",
      "alpha",
      AGENTS,
    );
    expect(rows.map((m) => [m.from, m.text])).toEqual([
      ["alpha", "review this"],
      ["beta", "nits only"],
    ]);
  });

  it("does not treat a routine or tool row as a bot transfer", () => {
    expect(
      peekPeerId(msg("system", "beta", "standup", { kind: "routine" }), AGENTS),
    ).toBe(null);
    expect(
      peekPeerId(msg("system", "beta", "path=foo", { kind: "tool" }), AGENTS),
    ).toBe(null);
    const rows = peekMessages(
      [
        msg("system", "alpha", "please review", { kind: "received" }),
        msg("system", "beta", "standup", { kind: "routine" }),
        msg("assistant", "beta", "looks good"),
      ],
      "alpha",
      "beta",
      AGENTS,
    );
    expect(rows.map((m) => [m.from, m.text])).toEqual([
      ["alpha", "please review"],
    ]);
  });

  it("drops envelope markers and a repeated echo of the tell", () => {
    const rows = peekMessages(
      [
        msg("system", "alpha", "[crew from:alpha]\nplease review", {
          kind: "received",
          peer: "alpha",
        }),
        msg("assistant", "beta", "[crew from:alpha]\nplease review", {
          peer: "alpha",
        }),
        msg("assistant", "beta", "on it", { peer: "alpha" }),
      ],
      "alpha",
      "beta",
      AGENTS,
    );
    expect(rows.map((m) => [m.from, m.text])).toEqual([
      ["alpha", "please review"],
      ["beta", "on it"],
    ]);
  });
});

// The rows below are what the daemon writes for a teammate's bot on another
// PC (`<alias>/<account>`), as read back from a run of scripts/remote-e2e.py.
describe("peekMessages with a bot on another PC", () => {
  const REMOTE = "lab/acc_q1ls5t5x89oxycyqq2uz";
  const ROSTER = new Set(["repc", "helper", REMOTE]);

  it("reads a teammate's tell to the representative and its replies", () => {
    const thread = [
      msg("system", REMOTE, "SLOW P1", { id: "r1", kind: "received", peer: REMOTE }),
      msg("assistant", "repc", "ACK SLOW P1", { id: "a1", peer: REMOTE }),
      msg("system", REMOTE, "P2", { id: "r2", kind: "received", peer: REMOTE }),
      msg("assistant", "repc", "ACK P2", { id: "a2", peer: REMOTE }),
    ];
    expect(peekPeerId(thread[0], ROSTER)).toBe(REMOTE);
    const rows = peekMessages(thread, REMOTE, "repc", ROSTER);
    expect(rows.map((m) => [m.from, m.text])).toEqual([
      [REMOTE, "SLOW P1"],
      ["repc", "ACK SLOW P1"],
      [REMOTE, "P2"],
      ["repc", "ACK P2"],
    ]);
  });

  it("reads the representative's tell out and the answer handed back", () => {
    const rows = peekMessages(
      [
        msg("system", `to:${REMOTE}`, "Q1", { id: "s1", kind: "sent" }),
        msg("system", REMOTE, "ACK Q1", { id: "h1", kind: "handoff" }),
        msg("assistant", "repc", "ACK ACK Q1", { id: "w1" }),
      ],
      REMOTE,
      "repc",
      ROSTER,
    );
    expect(rows.map((m) => [m.from, m.text])).toEqual([
      ["repc", "Q1"],
      [REMOTE, "ACK Q1"],
    ]);
  });

  // In the remote bot's own chat the local bot's asks were stored as sent:
  // each read as the remote bot's words, and the next ask dropped the reply
  // before it as if it were a tell back.
  it("keeps both rounds in the remote bot's chat with the bot that asked", () => {
    const rows = peekMessages(
      [
        msg("system", "repc", "Q1", { id: "t1", kind: "received", peer: "repc" }),
        msg("assistant", REMOTE, "ACK Q1", { id: "a1", peer: "repc" }),
        msg("system", "repc", "Q2", { id: "t2", kind: "received", peer: "repc" }),
        msg("assistant", REMOTE, "ACK Q2", { id: "a2", peer: "repc" }),
      ],
      "repc",
      REMOTE,
      ROSTER,
    );
    expect(rows.map((m) => [m.from, m.text])).toEqual([
      ["repc", "Q1"],
      [REMOTE, "ACK Q1"],
      ["repc", "Q2"],
      [REMOTE, "ACK Q2"],
    ]);
  });
});
