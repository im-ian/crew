import { describe, expect, it } from "vitest";
import { translate, type TFn } from "./i18n";
import {
  CLI_EFFORTS,
  cliFromCmd,
  effortOnCli,
  effortOptions,
  effortsFor,
  formatCmd,
  headerChip,
  headerModelLine,
  modelLine,
  modelRows,
  pinnedDefault,
} from "./options";
import type { Group } from "./types";

const t: TFn = (key, vars) => translate("ko", key, vars);

describe("modelRows", () => {
  it("leads with the default and names it when the CLI reports one", () => {
    const rows = modelRows({ models: ["gpt-5.4"], default: "gpt-5.6-sol", installed: true }, "", t);
    expect(rows.map((r) => [r.value, r.hint])).toEqual([
      ["", "gpt-5.6-sol"],
      ["gpt-5.4", undefined],
    ]);
  });

  it("says what each Claude alias is for", () => {
    const rows = modelRows({ models: ["sonnet", "fable"], installed: true }, "", t);
    expect(rows.map((r) => r.hint)).toEqual(["CLI 설정", "균형", undefined]);
  });

  it("keeps a saved model the CLI no longer lists, once", () => {
    const list = { models: ["opus"], installed: true };
    expect(modelRows(list, "old-model", t).map((r) => r.value)).toEqual(["", "opus", "old-model"]);
    expect(modelRows(list, "opus", t).map((r) => r.value)).toEqual(["", "opus"]);
    expect(modelRows(undefined, "", t).map((r) => r.value)).toEqual([""]);
  });
});

describe("modelLine", () => {
  it("names the CLI, the chosen model, and how hard it thinks", () => {
    expect(
      modelLine({ cmd: ["claude"], model: "opus", effort: "high" }, null, t),
    ).toBe("Claude · opus · effort high");
  });

  it("uses the CLI's reported default when the bot left the model empty", () => {
    expect(
      modelLine({ cmd: ["/opt/grok"], model: null, effort: "low" }, "grok-4.6", t),
    ).toBe("Grok · grok-4.6 · effort low");
  });

  it("says default until a model id is known, and for an unset effort", () => {
    expect(modelLine({ cmd: ["codex"], model: "  ", effort: "" }, "  ", t)).toBe(
      "Codex · 기본값 · effort 기본",
    );
  });

  it("stays quiet for a terminal command", () => {
    expect(modelLine({ cmd: ["python"], model: "opus", effort: "high" }, null, t)).toBe(
      null,
    );
  });

  it("names a prompt-mode CLI without a think level it does not take", () => {
    expect(modelLine({ cmd: ["gemini"], model: "", effort: "high" }, null, t)).toBe(
      "Gemini · 기본값",
    );
    expect(
      modelLine({ cmd: ["agy"], model: "gemini-3.8-flash-low", effort: "low" }, null, t),
    ).toBe("Antigravity · gemini-3.8-flash-low · effort low");
  });

  it("names a headless command by its program", () => {
    expect(
      modelLine({ cmd: ["my-ai", "--print"], headless: true, model: "", effort: "" }, null, t),
    ).toBe("명령 · my-ai");
  });

  it("starts the line with a group mark, and leaves the line alone when the mark is blank", () => {
    expect(modelLine({ cmd: ["gemini"], model: "flash", effort: "" }, null, t, "#Crew")).toBe(
      "#Crew · Gemini · flash",
    );
    expect(modelLine({ cmd: ["claude"], model: "opus", effort: "high" }, null, t, "#Crew")).toBe(
      "#Crew · Claude · opus · effort high",
    );
    expect(
      modelLine({ cmd: ["my-ai", "--print"], headless: true, model: "", effort: "" }, null, t, "#Crew"),
    ).toBe("#Crew · 명령 · my-ai");
    expect(modelLine({ cmd: ["claude"], model: "opus", effort: "high" }, null, t, "  ")).toBe(
      "Claude · opus · effort high",
    );
  });
});

describe("headerModelLine", () => {
  const agent = { id: "dev", cmd: ["claude"], model: "opus", effort: "high" };
  const crew: Group[] = [
    { id: "g1", name: "Crew", collapsed: false, items: ["agent:dev"] },
  ];

  it("puts #group at the start of the line", () => {
    expect(headerModelLine(agent, crew, null, t)).toBe("#Crew · Claude · opus · effort high");
  });

  it("follows a rename and a move, and adds nothing for a loose bot", () => {
    expect(headerModelLine(agent, [{ ...crew[0], name: "디자인" }], null, t)).toBe(
      "#디자인 · Claude · opus · effort high",
    );
    const moved: Group[] = [
      { ...crew[0], items: [] },
      { id: "g2", name: "서버", collapsed: false, items: ["agent:dev"] },
    ];
    expect(headerModelLine(agent, moved, null, t)).toBe("#서버 · Claude · opus · effort high");
    expect(headerModelLine(agent, [], null, t)).toBe("Claude · opus · effort high");
    expect(headerModelLine({ ...agent, id: "solo" }, crew, null, t)).toBe(
      "Claude · opus · effort high",
    );
  });

  it("shows only the group when the bot has no model line", () => {
    expect(
      headerModelLine({ id: "dev", cmd: ["python"], model: null, effort: null }, crew, null, t),
    ).toBe("#Crew");
  });

  it("ignores a blank group name", () => {
    expect(headerModelLine(agent, [{ ...crew[0], name: "  " }], null, t)).toBe(
      "Claude · opus · effort high",
    );
  });
});

describe("headerChip", () => {
  it("holds the AI, the model and a chosen effort", () => {
    expect(headerChip({ cmd: ["grok"], model: "grok-4", effort: "high" }, null, t)).toEqual({
      cli: "grok",
      model: "grok-4",
      effort: "high",
    });
  });

  it("leaves the CLI's default effort out, and names the default model it reported", () => {
    expect(headerChip({ cmd: ["claude"], model: null, effort: null }, "claude-opus-5-5", t)).toEqual({
      cli: "claude",
      model: "claude-opus-5-5",
      effort: null,
    });
    expect(headerChip({ cmd: ["claude"], model: "  ", effort: " " }, null, t)?.model).toBe(t("model.default"));
  });

  it("shows a custom command's program, and nothing for a bot with no CLI", () => {
    expect(headerChip({ cmd: ["/usr/local/bin/mybot", "--x"], headless: true }, null, t)).toEqual({
      cli: "custom",
      model: "mybot",
      effort: null,
    });
    expect(headerChip({ cmd: ["python"] }, null, t)).toBeNull();
  });
});

describe("cliFromCmd", () => {
  it("knows the preset binaries and leaves a terminal alone", () => {
    expect(cliFromCmd(["/opt/homebrew/bin/agy"])).toBe("agy");
    expect(cliFromCmd(["opencode"])).toBe("opencode");
    expect(cliFromCmd(["cat"])).toBeNull();
    expect(cliFromCmd(["my-ai"], true)).toBe("custom");
    expect(formatCmd(["my-ai", "say hi"])).toBe('my-ai "say hi"');
    expect(formatCmd(["my-ai", "C:\\tools\\ai"])).toBe('my-ai "C:\\\\tools\\\\ai"');
  });
});

describe("pinnedDefault", () => {
  it("pins an installed CLI's default id, or null when it has none", () => {
    expect(pinnedDefault({ installed: true, default: " grok-4.6 " })).toBe("grok-4.6");
    expect(pinnedDefault({ installed: true, default: "  " })).toBe(null);
    expect(pinnedDefault({ installed: true })).toBe(null);
  });

  it("leaves a missing CLI unknown even when a default string came back", () => {
    expect(pinnedDefault({ installed: false, default: "gpt-5.4" })).toBeUndefined();
  });
});

describe("efforts", () => {
  const names = (efforts: readonly string[], saved = "") =>
    effortOptions(efforts, saved, t).map((o) => [o.value, o.label]);

  it("shows each effort by the name its CLI takes, after the default", () => {
    expect(names(CLI_EFFORTS.claude!)).toEqual([
      ["", "기본"],
      ["low", "low"],
      ["medium", "medium"],
      ["high", "high"],
      ["xhigh", "xhigh"],
      ["max", "max"],
    ]);
    expect(names(CLI_EFFORTS.agy!).map(([v]) => v)).toEqual(["", "none", "low", "medium", "high", "xhigh", "max"]);
  });

  it("lists what each CLI takes, and none for one that takes none", () => {
    expect(CLI_EFFORTS.grok).toEqual(["low", "medium", "high", "xhigh"]);
    expect(CLI_EFFORTS.codex).toEqual(["low", "medium", "high", "xhigh", "max"]);
    expect(effortsFor("gemini", undefined, "")).toEqual([]);
    expect(effortsFor("claude", undefined, "")).toEqual(CLI_EFFORTS.claude);
  });

  it("takes the daemon's list once it has answered, and a model's own over it", () => {
    const list = {
      models: ["gpt-a", "gpt-b"],
      default: "gpt-a",
      installed: true,
      efforts: ["low", "high", "ultra"],
      modelEfforts: { "gpt-a": ["low", "medium"], "gpt-b": ["xhigh", "ultra"] },
    };
    expect(effortsFor("codex", list, "gpt-b")).toEqual(["xhigh", "ultra"]);
    // No model chosen is the CLI's default model.
    expect(effortsFor("codex", list, "")).toEqual(["low", "medium"]);
    expect(effortsFor("codex", list, "other")).toEqual(["low", "high", "ultra"]);
  });

  it("keeps a saved effort the CLI no longer lists, once", () => {
    expect(names(["low", "high"], "max").map(([v]) => v)).toEqual(["", "low", "high", "max"]);
    expect(names(["low", "high"], "high").map(([v]) => v)).toEqual(["", "low", "high"]);
  });

  it("keeps an effort moved to a CLI that takes it, and drops one it does not", () => {
    expect(effortOnCli("claude", "max")).toBe("max");
    expect(effortOnCli("grok", "max")).toBe("");
    expect(effortOnCli("agy", "none")).toBe("none");
    expect(effortOnCli("gemini", "high")).toBe("");
    expect(effortOnCli("claude", "")).toBe("");
  });

  it("names every effort as it is in the header", () => {
    for (const effort of ["none", "low", "medium", "high", "xhigh", "max"]) {
      expect(modelLine({ cmd: ["agy"], model: "m", effort }, null, t)).toBe(`Antigravity · m · effort ${effort}`);
    }
    expect(modelLine({ cmd: ["claude"], model: "opus", effort: "xhigh" }, null, t)).toBe(
      "Claude · opus · effort xhigh",
    );
  });
});
