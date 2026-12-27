import { beforeEach, describe, expect, it, vi } from "vitest";

type Fake = { onmessage: (e: unknown) => void };
const calls: { cmd: string; args: { on?: Fake } & Record<string, unknown> }[] = [];
let answer: () => Promise<void>;

vi.mock("@tauri-apps/api/core", () => ({
  Channel: class {
    onmessage: (e: unknown) => void = () => {};
  },
}));
vi.mock("./transport", () => ({
  invoke: (cmd: string, args: Record<string, unknown> = {}) => {
    calls.push({ cmd, args });
    return answer();
  },
}));

const scan = await import("./secretScan");
let state: ReturnType<typeof scan.useSecretScan>;
vi.mock("react", () => ({ useSyncExternalStore: (_: unknown, get: () => unknown) => get() }));
const read = () => (state = scan.useSecretScan());
const settle = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  calls.length = 0;
  answer = async () => {};
  scan.resetScan();
});

describe("the sweep over the desktop's commands", () => {
  it("waits for the result when the command answers first", async () => {
    scan.findSecrets();
    await settle();
    expect(calls[0].cmd).toBe("sweep_find");
    // Answered, but the result is still on its way down the channel.
    expect(read().run).toBe("finding");
    calls[0].args.on?.onmessage({ type: "sweep_found", ticket: 3, skipped: 0 });
    await settle();
    expect(read().run).toBe("found");

    scan.maskSecrets(["all/A"]);
    await settle();
    expect(calls[1].args).toMatchObject({ ticket: 3, ids: ["all/A"] });
    calls[1].args.on?.onmessage({ type: "sweep_done", masked_files: 1, masked: 1, report_only: 0, skipped: 0, cancelled: false });
    await settle();
    expect(read().run).toBe("done");
    expect(state.error).toBeNull();
  });

  it("shows the daemon's refusal", async () => {
    answer = () => Promise.reject("a sweep is already running");
    scan.findSecrets();
    await settle();
    expect(read().error).toEqual({ phase: "find", message: "a sweep is already running" });
  });
});
