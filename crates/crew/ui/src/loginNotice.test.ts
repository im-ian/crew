import { describe, expect, it } from "vitest";
import { newlySignedOut } from "./loginNotice";
import type { AgentInfo } from "./types";

const bot = (id: string, login?: string) => ({ id, login }) as unknown as AgentInfo;

describe("newlySignedOut", () => {
  it("says a signed-out CLI once for all its bots", () => {
    const first = newlySignedOut(new Set(), [bot("a", "claude"), bot("b", "claude"), bot("c")]);
    expect(first.fresh).toEqual(["claude"]);
    const again = newlySignedOut(first.next, [bot("a", "claude"), bot("b", "claude")]);
    expect(again.fresh).toEqual([]);
    const back = newlySignedOut(again.next, [bot("a"), bot("b")]);
    expect(back.fresh).toEqual([]);
    expect(newlySignedOut(back.next, [bot("a", "claude")]).fresh).toEqual(["claude"]);
  });
});
